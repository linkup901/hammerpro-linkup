//! CSEET: terrain buried inside solid brushes. VRAD lights every luxel of a displacement, and the ones inside a
//! brush are black. The lightmap blends them into the visible ground next to the brush (dark blotches along the
//! edge; measured with a hill through a floor: 40 % of the luxels up to 8 units above it lost half their light).

use std::collections::HashSet;

use glam::DVec3;

use super::checks::{Materials, content_class, face_problem};
use super::snapshot::{MapSnapshot, SolidRec};
use crate::duplicates::ContentClass;
use crate::problems::{Problem, Severity};
use crate::selection::{FaceRef, ObjRef};
use crate::scene::Owner;

/// A vertex this deep inside a brush (units) is buried; shallower ones are terrain resting against it.
const DEPTH: f64 = 1.0;
/// One brush burying fewer vertices than this is an ordinary wall or foundation standing in the ground.
pub const MIN_BURIED: usize = 64;

fn depth_inside(s: &SolidRec, p: DVec3) -> f64 {
    s.geom.faces.iter().filter_map(|f| f.vertices.first().map(|v| (*v - p).dot(f.plane.normal))).fold(f64::INFINITY, f64::min)
}

pub(crate) fn check_buried_terrain(snap: &MapSnapshot, mats: &mut Materials<'_>, out: &mut Vec<Problem>) {
    let terrain: Vec<_> = snap
        .solids
        .iter()
        .filter(|s| s.geom.valid && s.has_disp() && snap.is_visible(ObjRef::Solid(s.id)))
        .flat_map(|s| {
            s.disp_meshes.iter().enumerate().filter_map(move |(i, m)| {
                m.as_ref().map(|m| (FaceRef { solid: s.id, side: i }, m))
            })
        })
        .collect();
    if terrain.is_empty() {
        return;
    }
    let details: HashSet<_> = snap
        .entities
        .iter()
        .filter(|r| r.entity.classname.eq_ignore_ascii_case("func_detail"))
        .map(|r| r.entity.id)
        .collect();
    let mut buried: Vec<Vec<bool>> = terrain.iter().map(|(_, m)| vec![false; m.positions.len()]).collect();
    let mut faces: Vec<FaceRef> = Vec::new();
    let mut brushes: Vec<ObjRef> = Vec::new();
    for s in &snap.solids {
        let still = match s.owner {
            Owner::World => true,
            Owner::Entity(e) => details.contains(&e),
        };
        if !still || !s.geom.valid || s.has_disp() || !snap.is_visible(ObjRef::Solid(s.id)) {
            continue;
        }
        let near: Vec<usize> = (0..terrain.len())
            .filter(|&i| {
                let b = &terrain[i].1.aabb;
                b.min.cmplt(s.bounds.max).all() && b.max.cmpgt(s.bounds.min).all()
            })
            .collect();
        if near.is_empty() || !matches!(content_class(snap, s, &mut |id| mats.facts(id)), Some(ContentClass::Solid)) {
            continue;
        }
        let mut count = 0usize;
        let mut hit = Vec::new();
        for i in near {
            let before = count;
            for (v, p) in terrain[i].1.positions.iter().enumerate() {
                if depth_inside(s, *p) > DEPTH {
                    buried[i][v] = true;
                    count += 1;
                }
            }
            if count > before {
                hit.push(terrain[i].0);
            }
        }
        if count >= MIN_BURIED {
            brushes.push(ObjRef::Solid(s.id));
            faces.extend(hit);
        }
    }
    let whole: Vec<FaceRef> = terrain
        .iter()
        .zip(&buried)
        .filter(|(_, b)| !b.is_empty() && b.iter().all(|x| *x))
        .map(|((f, _), _)| *f)
        .collect();
    if whole.is_empty() && brushes.is_empty() {
        return;
    }
    let (n_whole, n_brushes) = (whole.len(), brushes.len());
    faces.extend(whole);
    let mut seen = HashSet::new();
    faces.retain(|f| seen.insert(*f));
    let mut p = face_problem(
        Severity::Info,
        "buried_terrain",
        format!(
            "Terrain is buried inside {n_brushes} solid brushes ({} displacements, {n_whole} completely): the light on \
             the buried part is black and can leave dark blotches on the ground next to the brush. Remove the buried \
             displacements or lower them under the brush",
            faces.len()
        ),
        faces,
        false,
    )
    .with_args(Vec::new());
    p.args = vec![n_brushes.to_string(), p.faces.len().to_string(), n_whole.to_string()];
    p.objects.extend(brushes);
    out.push(p);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;
    use crate::limits::checks::{CheckOptions, NoKnowledge, check_snapshot};
    use crate::tests::box_sides;

    fn run(brush: Option<(DVec3, DVec3, &str)>) -> Option<Problem> {
        let mut doc = Document::new_empty();
        let id = doc
            .create_solid(box_sides(DVec3::ZERO, DVec3::new(512.0, 512.0, 16.0), "GRASS/A"), Owner::World)
            .expect("ground");
        let snap = MapSnapshot::capture(&doc);
        let f = snap.solids[0].geom.faces.iter().find(|f| f.plane.normal.z > 0.9).expect("top").side_index;
        doc.create_displacements(&[FaceRef { solid: id, side: f }], 4).expect("disp");
        if let Some((a, b, m)) = brush {
            doc.create_solid(box_sides(a, b, m), Owner::World).expect("brush");
        }
        let snap = MapSnapshot::capture(&doc);
        check_snapshot(&snap, &NoKnowledge, &CheckOptions::default()).into_iter().find(|p| p.code == "buried_terrain")
    }

    #[test]
    fn a_floor_over_the_terrain_is_reported_and_a_wall_is_not() {
        let v = DVec3::new;
        assert!(run(None).is_none());
        assert!(run(Some((v(100.0, 100.0, 0.0), v(132.0, 400.0, 200.0), "CONCRETE/A"))).is_none(), "a wall");
        assert!(run(Some((v(0.0, 0.0, 16.0), v(512.0, 512.0, 64.0), "CONCRETE/A"))).is_none(), "resting on it");
        assert!(run(Some((v(-8.0, -8.0, 0.0), v(520.0, 520.0, 64.0), "TOOLS/TOOLSTRIGGER"))).is_none(), "not solid");
        let part = run(Some((v(-8.0, -8.0, 0.0), v(300.0, 520.0, 64.0), "CONCRETE/A"))).expect("half");
        assert_eq!((part.args[0].as_str(), part.args[2].as_str(), part.severity), ("1", "0", Severity::Info));
        let whole = run(Some((v(-8.0, -8.0, 0.0), v(520.0, 520.0, 64.0), "CONCRETE/A"))).expect("whole");
        assert_eq!(whole.args[2], "1");
        assert_eq!(whole.objects.len(), 2, "the ground and the brush");
    }
}
