//! CSEET: live re-check of auto-nodraw. Nodraw faces of solids in an "Auto nodraw (<mode>)" visgroup are
//! tested again with the visibility pass that chose them; a face an eye can now see (a wall was moved,
//! a floor added...) is reported. Only those faces are tested, and nothing runs when there are none.
//! Displacement floors are not used here (the snapshot has no displacement meshes), only brush floors.

use std::collections::HashSet;
use std::sync::Arc;

use super::snapshot::MapSnapshot;
use crate::ops::nodraw_auto::{AutoNodrawJob, VisSolid, is_eye_class, is_nodraw_material, walkable_material};
use crate::ops::nodraw_vis::NodrawMode;
use crate::problems::{Problem, Severity};
use crate::scene::Owner;
use crate::{FaceRef, Id, ObjRef};

pub const CODE: &str = "auto_nodraw_visible";

/// Only eyes this close to the re-checked faces are used, so the check stays cheap on big maps.
const FOCUS: f64 = 4096.0;

fn see_through(material: &str) -> bool {
    crate::ops::may_be_see_through(material)
}

pub fn check_auto_nodraw(snap: &MapSnapshot, out: &mut Vec<Problem>) {
    if snap.auto_nodraw_groups.is_empty() || snap.auto_nodraw_sides.is_empty() {
        return;
    }
    let mode_of = |s: &[Id]| -> Option<NodrawMode> {
        // The strongest mode wins when a solid is in several groups (it has the widest eye spacing).
        let mut best: Option<NodrawMode> = None;
        for (g, m) in snap.auto_nodraw_groups.iter() {
            if s.contains(g) {
                let rank = |m: NodrawMode| match m {
                    NodrawMode::Safe => 0,
                    NodrawMode::Smart => 1,
                    NodrawMode::Aggressive => 2,
                };
                if best.is_none_or(|b| rank(*m) > rank(b)) {
                    best = Some(*m);
                }
            }
        }
        best
    };
    let details: HashSet<Id> = snap
        .entities
        .iter()
        .filter(|r| crate::ops::is_detail_class(&r.entity.classname))
        .map(|r| r.entity.id)
        .collect();
    let is_ours = |x: &super::snapshot::SideRec| {
        !x.disp && snap.auto_nodraw_sides.contains(&x.id) && is_nodraw_material(snap.material_key(x.material))
    };
    // Is there any face to test at all? (cheap early exit)
    let any = snap.solids.iter().any(|s| {
        !s.visgroups.is_empty()
            && mode_of(&s.visgroups).is_some()
            && s.sides.iter().any(|x| is_ours(x))
    });
    if !any {
        return;
    }
    let mut jobs: Vec<(NodrawMode, AutoNodrawJob)> = Vec::new();
    let fixed: Vec<_> =
        snap.entities.iter().filter(|r| is_eye_class(&r.entity.classname)).filter_map(|r| r.entity.origin()).collect();
    let mut base: Vec<VisSolid> = Vec::new();
    let mut modes: Vec<Option<NodrawMode>> = Vec::new();
    let mut index: Vec<usize> = Vec::new();
    let mut world: Vec<bool> = Vec::new();
    for (i, s) in snap.solids.iter().enumerate() {
        if !s.geom.valid || !snap.is_visible(ObjRef::Solid(s.id)) {
            continue;
        }
        let ok = match s.owner {
            Owner::World => true,
            Owner::Entity(e) => details.contains(&e),
        };
        if !ok {
            continue;
        }
        let has_disp = s.has_disp();
        let blocks = !has_disp && s.sides.iter().all(|x| !see_through(snap.material_key(x.material)));
        let floors = s
            .geom
            .faces
            .iter()
            .map(|f| s.sides.get(f.side_index).is_some_and(|x| !x.disp && walkable_material(snap.material_key(x.material))))
            .collect();
        let mode = if s.visgroups.is_empty() { None } else { mode_of(&s.visgroups) };
        modes.push(mode);
        index.push(i);
        world.push(s.owner == Owner::World);
        base.push(VisSolid {
            id: s.id,
            geom: Arc::clone(&s.geom),
            blocks,
            candidates: Vec::new(),
            floors,
            disp: Vec::new(),
        });
    }
    for mode in [NodrawMode::Safe, NodrawMode::Smart, NodrawMode::Aggressive] {
        if !modes.contains(&Some(mode)) {
            continue;
        }
        let mut solids = base.clone();
        for ((vs, m), i) in solids.iter_mut().zip(&modes).zip(&index) {
            let s = snap.solids.get(*i);
            vs.candidates = vs
                .geom
                .faces
                .iter()
                .map(|f| {
                    *m == Some(mode) && s.and_then(|r| r.sides.get(f.side_index)).is_some_and(is_ours)
                })
                .collect();
        }
        jobs.push((mode, AutoNodrawJob { solids, fixed_eyes: fixed.clone(), focus_radius: Some(FOCUS) }));
    }
    let mut faces: Vec<FaceRef> = Vec::new();
    for (mode, job) in &jobs {
        // Safe faces were never tested against eyes: use Smart's eyes for them. No margin: a face is
        // reported only when a ray really reaches it.
        let Some(mut p) = mode.params().or_else(|| NodrawMode::Smart.params()) else { continue };
        p.margin = 0.0;
        let (hidden, _) = job.run(&p);
        let hidden: HashSet<FaceRef> = hidden.into_iter().collect();
        for s in &job.solids {
            for (f, c) in s.geom.faces.iter().zip(&s.candidates) {
                let r = FaceRef { solid: s.id, side: f.side_index };
                if *c && !hidden.contains(&r) {
                    faces.push(r);
                }
            }
        }
    }
    if faces.is_empty() {
        return;
    }
    // Faces still entirely covered by other brushes (what Safe finds) are fine even if a ray slips
    // along a seam between the covering brushes.
    let flagged: HashSet<FaceRef> = faces.iter().copied().collect();
    let cover: Vec<hp_geom::CoverageSolid> = base
        .iter()
        .zip(&world)
        .map(|(vs, w)| hp_geom::CoverageSolid {
            geom: Arc::clone(&vs.geom),
            candidates: vs.geom.faces.iter().map(|f| flagged.contains(&FaceRef { solid: vs.id, side: f.side_index })).collect(),
            covers: *w && vs.blocks,
        })
        .collect();
    let covered: HashSet<FaceRef> = hp_geom::hidden_faces(&cover)
        .into_iter()
        .filter_map(|h| {
            let vs = base.get(h.solid)?;
            Some(FaceRef { solid: vs.id, side: vs.geom.faces.get(h.face)?.side_index })
        })
        .collect();
    faces.retain(|f| !covered.contains(f));
    if faces.is_empty() {
        return;
    }
    faces.sort_unstable();
    faces.dedup();
    let n = faces.len();
    let mut objects: Vec<ObjRef> = faces.iter().map(|f| ObjRef::Solid(f.solid)).collect();
    objects.dedup();
    let mut p = Problem::new(
        Severity::Warning,
        CODE,
        format!("{n} auto-nodraw faces can now be seen by the player (they render as holes in game)"),
        objects,
        false,
    )
    .with_args(vec![n.to_string()]);
    p.faces = faces;
    out.push(p);
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use glam::DVec3;

    use super::*;
    use crate::Document;
    use crate::ops::nodraw_vis::NodrawMode;
    use crate::tests::box_sides;

    fn run(doc: &Document) -> Vec<Problem> {
        let snap = MapSnapshot::capture(doc);
        let mut out = Vec::new();
        check_auto_nodraw(&snap, &mut out);
        out
    }

    #[test]
    fn flags_auto_nodraw_faces_that_become_visible() {
        let mut doc = Document::new_empty();
        doc.create_solid(box_sides(DVec3::new(-1024.0, -1024.0, -16.0), DVec3::new(1000.0, 1024.0, 0.0), "DEV/FLOOR"), Owner::World)
            .expect("floor");
        let wall = doc
            .create_solid(
                box_sides(DVec3::new(1000.0, -4096.0, -16.0), DVec3::new(1016.0, 4096.0, 4096.0), "TOOLS/TOOLSNODRAW"),
                Owner::World,
            )
            .expect("wall");
        doc.create_solid(box_sides(DVec3::new(1500.0, -32.0, 0.0), DVec3::new(1564.0, 32.0, 64.0), "WOOD/BOX"), Owner::World)
            .expect("hidden");
        assert!(run(&doc).is_empty(), "no auto-nodraw visgroup: nothing to check");
        let found = doc.find_auto_nodraw(NodrawMode::Smart);
        doc.apply_auto_nodraw(&found, NodrawMode::Smart).expect("apply");
        assert!(run(&doc).is_empty(), "{:?}", run(&doc));
        // Remove the wall: the faces behind it are now in plain view.
        doc.delete(&[ObjRef::Solid(wall)]).expect("delete");
        let out = run(&doc);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].code, CODE);
        assert!(!out[0].faces.is_empty());
    }
}