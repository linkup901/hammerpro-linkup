//! CSEET: auto-nodraw on an open map, in the three strengths of [`NodrawMode`].
//!
//! Builds the inputs of [`super::nodraw_vis`] from the map:
//! - blockers: valid, visible world and `func_detail` solids whose sides are all opaque and not displacements;
//! - candidates: the same faces as Hammer Pro's "Nodraw on hidden faces" (world/`func_detail`, not a
//!   displacement, not a `tools/*` material);
//! - floors: upward faces (normal z > 0.7) of world/`func_detail` brushes whose material is not a non-walkable
//!   tool (nodraw, skybox, black, hint, skip, trigger...), plus the upward parts of displacement surfaces;
//! - fixed eyes: origins of `info_player_*`, `point_viewcontrol` and `point_camera`.
//!
//! Applied faces' solids are put in a visgroup named "Auto nodraw (<mode>)" so a live check can re-test them
//! after later edits (see `limits::auto_nodraw`).

use std::collections::HashSet;
use std::sync::Arc;

use glam::DVec3;
use hp_geom::{DispMesh, SolidGeom};

use super::nodraw_vis::{Blocker, BlockerGrid, Candidate, NodrawMode, VisParams, eye_points, unseen};
use crate::{Document, FaceRef, Id, ObjRef, Owner};

const VISGROUP_HEAD: &str = "auto nodraw (";

/// Extra VMF block listing the side ids turned into nodraw by auto-nodraw (so the live re-check tests only
/// those, not nodraw faces the mapper made by hand). Hammer ignores it.
pub const SIDES_BLOCK: &str = "cseet_auto_nodraw";
const SIDES_KEY: &str = "sides";
const SIDES_PER_KEY: usize = 100;

/// The side ids recorded in [`SIDES_BLOCK`].
pub fn recorded_sides(block: Option<&hp_kv::Block>) -> Vec<Id> {
    block
        .into_iter()
        .flat_map(|b| b.props.iter())
        .filter(|(k, _)| k.eq_ignore_ascii_case(SIDES_KEY))
        .flat_map(|(_, v)| v.split_whitespace().filter_map(|x| x.parse().ok()))
        .collect()
}

fn sides_block(ids: &[Id]) -> hp_kv::Block {
    let mut b = hp_kv::Block::new(SIDES_BLOCK);
    for chunk in ids.chunks(SIDES_PER_KEY) {
        let v: Vec<String> = chunk.iter().map(ToString::to_string).collect();
        b.props.push((SIDES_KEY.to_owned(), v.join(" ")));
    }
    b
}

/// Name of the visgroup that receives the solids changed by one mode.
pub fn visgroup_name(mode: NodrawMode) -> String {
    format!("Auto nodraw ({})", mode.id())
}

/// The mode of an "Auto nodraw (<mode>)" visgroup name, if it is one.
pub fn mode_of_visgroup(name: &str) -> Option<NodrawMode> {
    let n = name.trim().to_ascii_lowercase();
    let rest = n.strip_prefix(VISGROUP_HEAD)?.strip_suffix(')')?;
    [NodrawMode::Safe, NodrawMode::Smart, NodrawMode::Aggressive].into_iter().find(|m| m.id() == rest.trim())
}

fn clean_material(material: &str) -> String {
    let m = material.trim().to_ascii_lowercase().replace('\\', "/");
    m.strip_prefix("materials/").map_or_else(|| m.clone(), str::to_owned)
}

/// Can a player stand on a face with this material? Tool textures are not walked on, except clips.
pub fn walkable_material(material: &str) -> bool {
    let m = clean_material(material);
    match m.strip_prefix("tools/") {
        Some(t) => t.contains("clip"),
        None => true,
    }
}

pub fn is_nodraw_material(material: &str) -> bool {
    clean_material(material) == "tools/toolsnodraw"
}

/// Is this class a fixed eye (player start, scripted camera)?
pub fn is_eye_class(class: &str) -> bool {
    let c = class.trim().to_ascii_lowercase();
    c.starts_with("info_player_") || c == "point_viewcontrol" || c == "point_camera"
}

/// One solid as seen by the visibility pass.
#[derive(Clone, Debug)]
pub struct VisSolid {
    pub id: Id,
    pub geom: Arc<SolidGeom>,
    /// Blocks sight (all sides opaque, no displacement).
    pub blocks: bool,
    /// Per `geom.faces` entry: may this face be tested?
    pub candidates: Vec<bool>,
    /// Per `geom.faces` entry: is this face a walkable floor?
    pub floors: Vec<bool>,
    /// Displacement surfaces of the solid (their upward parts are floors).
    pub disp: Vec<Arc<DispMesh>>,
}

/// Everything the visibility pass needs, owned so it can run on a worker thread.
#[derive(Clone, Debug, Default)]
pub struct AutoNodrawJob {
    pub solids: Vec<VisSolid>,
    pub fixed_eyes: Vec<DVec3>,
    /// When set, only floors and eyes within this distance of the candidate faces are used (the live
    /// re-check uses it to stay cheap on big maps; a face seen only from farther away is not reported).
    pub focus_radius: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutoNodrawStats {
    pub blockers: usize,
    pub candidates: usize,
    pub eyes: usize,
}

fn blocker_of(g: &SolidGeom) -> Blocker {
    Blocker { planes: g.faces.iter().map(|f| (f.plane.normal, f.plane.dist)).collect(), min: g.aabb.min, max: g.aabb.max }
}
/// Upward points of a displacement, about `step` apart.
fn disp_floor_points(mesh: &DispMesh, step: f64) -> Vec<DVec3> {
    let row = mesh.row_len.max(1);
    let n = mesh.positions.len();
    if n < 2 || row < 2 {
        return Vec::new();
    }
    let spacing = mesh.positions[0].distance(mesh.positions[1]).max(1.0);
    let stride = ((step / spacing).floor() as usize).clamp(1, row - 1);
    let mut out = Vec::new();
    for (i, p) in mesh.positions.iter().enumerate() {
        let (r, c) = (i / row, i % row);
        let edge = r == row - 1 || c == row - 1;
        if (r % stride != 0 && !edge) || (c % stride != 0 && !edge) {
            continue;
        }
        let up = mesh.normals.get(i).map_or(mesh.face_normal.z, |n| n.z);
        if up > 0.7 {
            out.push(*p);
        }
    }
    out
}

/// Eyes above single floor points (displacements), like [`eye_points`] does for polygons.
fn eyes_above(points: &[DVec3], grid: &BlockerGrid<'_>, p: &VisParams) -> Vec<DVec3> {
    let mut eyes = Vec::new();
    let mut seen = Vec::new();
    for f in points {
        let floor = *f + DVec3::Z;
        for h in p.eye_heights {
            let eye = *f + DVec3::Z * *h;
            if grid.inside_any(eye) || !grid.clear(floor, eye, None, &mut seen) {
                break;
            }
            eyes.push(eye);
        }
    }
    eyes
}

/// Drop eyes closer than a few units to one already kept (neighbouring floors share edges).
fn dedup_eyes(eyes: Vec<DVec3>, step: f64) -> Vec<DVec3> {
    let q = (step * 0.25).max(4.0);
    let mut keys = HashSet::with_capacity(eyes.len());
    eyes.into_iter()
        .filter(|e| keys.insert(((e.x / q).round() as i64, (e.y / q).round() as i64, (e.z / 4.0).round() as i64)))
        .collect()
}

/// Union of two face lists, sorted.
pub fn merge_faces(mut a: Vec<FaceRef>, b: Vec<FaceRef>) -> Vec<FaceRef> {
    a.extend(b);
    a.sort_unstable();
    a.dedup();
    a
}

impl AutoNodrawJob {
    /// Solids whose geometry the result depends on (to detect edits made while it ran).
    pub fn deps(&self) -> Vec<(Id, Arc<SolidGeom>)> {
        self.solids.iter().map(|s| (s.id, Arc::clone(&s.geom))).collect()
    }

    /// Candidate faces no eye can see.
    pub fn run(&self, p: &VisParams) -> (Vec<FaceRef>, AutoNodrawStats) {
        let mut blockers = Vec::new();
        let mut bidx = vec![usize::MAX; self.solids.len()];
        for (i, s) in self.solids.iter().enumerate() {
            if s.blocks && s.geom.valid {
                bidx[i] = blockers.len();
                blockers.push(blocker_of(&s.geom));
            }
        }
        let mut floors: Vec<Vec<DVec3>> = Vec::new();
        let mut points: Vec<DVec3> = Vec::new();
        let mut cands: Vec<Candidate> = Vec::new();
        let mut refs: Vec<FaceRef> = Vec::new();
        for (i, s) in self.solids.iter().enumerate() {
            for (k, f) in s.geom.faces.iter().enumerate() {
                if f.vertices.len() < 3 {
                    continue;
                }
                if s.floors.get(k).copied().unwrap_or(false) && f.plane.normal.z > 0.7 {
                    floors.push(f.vertices.clone());
                }
                if s.candidates.get(k).copied().unwrap_or(false) {
                    cands.push(Candidate {
                        owner: bidx[i],
                        normal: f.plane.normal,
                        poly: f.vertices.clone(),
                    });
                    refs.push(FaceRef { solid: s.id, side: f.side_index });
                }
            }
            for m in &s.disp {
                points.extend(disp_floor_points(m, p.floor_step));
            }
        }
        let mut stats = AutoNodrawStats { blockers: blockers.len(), candidates: cands.len(), eyes: 0 };
        if cands.is_empty() {
            return (Vec::new(), stats);
        }
        let mut fixed = self.fixed_eyes.clone();
        if let Some(r) = self.focus_radius {
            let mut lo = DVec3::splat(f64::MAX);
            let mut hi = DVec3::splat(f64::MIN);
            for v in cands.iter().flat_map(|c| c.poly.iter()) {
                lo = lo.min(*v);
                hi = hi.max(*v);
            }
            let (lo, hi) = (lo - DVec3::splat(r), hi + DVec3::splat(r));
            let near = |v: &DVec3| v.cmpge(lo).all() && v.cmple(hi).all();
            floors.retain(|f| {
                let mut a = f[0];
                let mut b = f[0];
                for v in f {
                    a = a.min(*v);
                    b = b.max(*v);
                }
                a.cmple(hi).all() && b.cmpge(lo).all()
            });
            points.retain(near);
            fixed.retain(near);
        }
        let grid = BlockerGrid::new(&blockers, 256.0);
        let mut eyes = eye_points(&floors, &fixed, &grid, p);
        eyes.extend(eyes_above(&points, &grid, p));
        let eyes = dedup_eyes(eyes, p.floor_step);
        stats.eyes = eyes.len();
        let hidden = unseen(&cands, &blockers, &eyes, p);
        (hidden.into_iter().filter_map(|i| refs.get(i).copied()).collect(), stats)
    }
}
impl Document {
    /// The visibility inputs of the open map (visible objects only).
    pub fn auto_nodraw_job(&self) -> AutoNodrawJob {
        let mut solids = Vec::new();
        for n in self.scene.solids.values() {
            let id = n.solid.id;
            if !n.geom.valid || !self.is_solid_visible(id) {
                continue;
            }
            let world = n.owner == Owner::World;
            let detail = match n.owner {
                Owner::Entity(e) => self.scene.entities.get(&e).is_some_and(|en| super::is_detail_class(&en.entity.classname)),
                Owner::World => false,
            };
            if !world && !detail {
                continue;
            }
            let has_disp = n.solid.sides.iter().any(|s| s.disp.is_some());
            let blocks = !has_disp && n.solid.sides.iter().all(|s| !super::csg::may_be_see_through(&s.material));
            let side = |f: &hp_geom::FaceGeom| n.solid.sides.get(f.side_index);
            let candidates = n
                .geom
                .faces
                .iter()
                .map(|f| side(f).is_some_and(|s| s.disp.is_none() && !clean_material(&s.material).starts_with("tools/")))
                .collect();
            let floors = n
                .geom
                .faces
                .iter()
                .map(|f| side(f).is_some_and(|s| s.disp.is_none() && walkable_material(&s.material)))
                .collect();
            let disp = n.disp.iter().flatten().cloned().collect();
            solids.push(VisSolid { id, geom: Arc::clone(&n.geom), blocks, candidates, floors, disp });
        }
        let fixed_eyes = self
            .scene
            .entities
            .values()
            .filter(|n| is_eye_class(&n.entity.classname))
            .filter_map(|n| n.entity.origin())
            .collect();
        AutoNodrawJob { solids, fixed_eyes, focus_radius: None }
    }

    /// Faces to turn into nodraw for a mode: Hammer Pro's hidden faces for Safe; for Smart/Aggressive the
    /// same plus every face no eye can see (sorted, no duplicate).
    pub fn find_auto_nodraw(&self, mode: NodrawMode) -> Vec<FaceRef> {
        let safe = self.find_hidden_faces();
        match mode.params() {
            None => safe,
            Some(p) => merge_faces(safe, self.auto_nodraw_job().run(&p).0),
        }
    }

    /// The visgroup called `name` (case ignored, any level), if there is one.
    pub fn visgroup_by_name(&self, name: &str) -> Option<Id> {
        let mut stack: Vec<&hp_vmf::VisGroup> = self.scene.visgroups.iter().collect();
        while let Some(g) = stack.pop() {
            if g.name.eq_ignore_ascii_case(name) {
                return Some(g.id);
            }
            stack.extend(g.children.iter());
        }
        None
    }

    /// Nodraw on `faces` and their solids into the "Auto nodraw (<mode>)" visgroup, as one undo step.
    pub fn apply_auto_nodraw(&mut self, faces: &[FaceRef], mode: NodrawMode) -> crate::EditResult<usize> {
        let mut objs: Vec<ObjRef> = Vec::new();
        for f in faces {
            let o = ObjRef::Solid(f.solid);
            if !objs.contains(&o) {
                objs.push(o);
            }
        }
        let name = visgroup_name(mode);
        let existing = self.visgroup_by_name(&name);
        let mut ids = recorded_sides(self.extra_block(SIDES_BLOCK));
        for f in faces {
            if let Some(s) = self.scene.solids.get(&f.solid).and_then(|n| n.solid.sides.get(f.side))
                && !super::csg::is_nodraw(&s.material)
            {
                ids.push(s.id);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        self.tx("Auto nodraw", |doc| {
            let n = doc.apply_nodraw(faces)?;
            doc.set_extra_block(SIDES_BLOCK, sides_block(&ids))?;
            match existing {
                Some(id) => {
                    doc.add_to_visgroup_unchecked(id, &objs);
                }
                None => {
                    doc.create_visgroup(&name, None, &objs)?;
                }
            }
            Ok(n)
        })
    }
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use glam::DVec3;
    use hp_geom::Plane;

    use super::*;
    use crate::tests::box_sides;

    fn face(doc: &Document, id: Id, normal: DVec3) -> FaceRef {
        let n = doc.scene().solid(id).expect("solid");
        let i = n.solid.sides.iter().position(|s| Plane::from_side(s).is_some_and(|p| p.normal == normal));
        FaceRef { solid: id, side: i.expect("face") }
    }

    /// A floor the player walks on, a nodraw wall closing it at x=1000, a box far behind the wall
    /// and a box in plain view on the floor.
    fn scene() -> (Document, Id, Id, Id) {
        let mut doc = Document::new_empty();
        let floor = doc
            .create_solid(box_sides(DVec3::new(-1024.0, -1024.0, -16.0), DVec3::new(1000.0, 1024.0, 0.0), "DEV/FLOOR"), Owner::World)
            .expect("floor");
        doc.create_solid(
            box_sides(DVec3::new(1000.0, -4096.0, -16.0), DVec3::new(1016.0, 4096.0, 4096.0), "TOOLS/TOOLSNODRAW"),
            Owner::World,
        )
        .expect("wall");
        let hidden = doc
            .create_solid(box_sides(DVec3::new(1500.0, -32.0, 0.0), DVec3::new(1564.0, 32.0, 64.0), "WOOD/BOX"), Owner::World)
            .expect("hidden");
        let open = doc
            .create_solid(box_sides(DVec3::new(-200.0, -32.0, 0.0), DVec3::new(-136.0, 32.0, 64.0), "WOOD/BOX"), Owner::World)
            .expect("open");
        doc.clear_history();
        (doc, floor, hidden, open)
    }

    #[test]
    fn names_round_trip() {
        for m in [NodrawMode::Safe, NodrawMode::Smart, NodrawMode::Aggressive] {
            assert_eq!(mode_of_visgroup(&visgroup_name(m)), Some(m));
        }
        assert_eq!(mode_of_visgroup("auto NODRAW ( smart )"), Some(NodrawMode::Smart));
        assert_eq!(mode_of_visgroup("Auto nodraw"), None);
        assert!(walkable_material("TOOLS/TOOLSPLAYERCLIP") && !walkable_material("tools/toolsnodraw"));
        assert!(walkable_material("concrete/floor01") && is_nodraw_material("Materials\\Tools\\ToolsNodraw"));
        assert!(is_eye_class("info_player_start") && is_eye_class("point_camera") && !is_eye_class("prop_static"));
    }

    #[test]
    fn smart_finds_faces_behind_the_wall_only() {
        let (doc, floor, hidden, open) = scene();
        for mode in [NodrawMode::Smart, NodrawMode::Aggressive] {
            let found = doc.find_auto_nodraw(mode);
            assert!(found.contains(&face(&doc, hidden, DVec3::NEG_X)), "{mode:?} {found:?}");
            assert!(found.contains(&face(&doc, floor, DVec3::NEG_Z)), "{mode:?}");
            assert!(!found.contains(&face(&doc, floor, DVec3::Z)), "{mode:?}");
            assert!(!found.contains(&face(&doc, open, DVec3::NEG_X)) && !found.contains(&face(&doc, open, DVec3::Z)), "{mode:?}");
            // The box's top is a floor: eyes stand there and see its top.
            assert!(!found.contains(&face(&doc, hidden, DVec3::Z)), "{mode:?}");
        }
        assert_eq!(doc.find_auto_nodraw(NodrawMode::Safe), doc.find_hidden_faces());
        let smart = doc.find_auto_nodraw(NodrawMode::Smart);
        assert!(doc.find_hidden_faces().iter().all(|f| smart.contains(f)), "smart includes safe");
    }

    #[test]
    fn fixed_eye_sees_over_the_wall() {
        let (mut doc, _, hidden, _) = scene();
        doc.create_point_entity("info_player_start", DVec3::new(1300.0, 0.0, 32.0), &[]).expect("start");
        let found = doc.find_auto_nodraw(NodrawMode::Smart);
        assert!(!found.contains(&face(&doc, hidden, DVec3::NEG_X)), "{found:?}");
    }

    #[test]
    fn apply_goes_to_one_visgroup_in_one_step() {
        let (mut doc, _, _, _) = scene();
        let found = doc.find_auto_nodraw(NodrawMode::Smart);
        assert!(!found.is_empty());
        let n = crate::tests::check_undo_redo(&mut doc, |d| d.apply_auto_nodraw(&found, NodrawMode::Smart).expect("apply"));
        assert_eq!(n, found.len());
        let gid = doc.visgroup_by_name("Auto nodraw (smart)").expect("visgroup");
        assert_eq!(recorded_sides(doc.extra_block(SIDES_BLOCK)).len(), found.len());
        for f in &found {
            let s = doc.scene().solid(f.solid).expect("solid");
            assert!(s.solid.editor.visgroup_ids.contains(&gid));
            assert!(is_nodraw_material(&s.solid.sides[f.side].material));
        }
        doc.undo();
        assert!(doc.visgroup_by_name("Auto nodraw (smart)").is_none());
    }

    /// `CSEET_NODRAW_VMF=<path> cargo test --release -p hp-editor auto_nodraw_on_vmf -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a VMF path in CSEET_NODRAW_VMF"]
    fn auto_nodraw_on_vmf() {
        let Ok(path) = std::env::var("CSEET_NODRAW_VMF") else { return };
        let t = std::time::Instant::now();
        let mut doc = Document::open(std::path::Path::new(&path)).expect("open");
        println!("loaded {path} in {:.2}s", t.elapsed().as_secs_f64());
        let t = std::time::Instant::now();
        let safe = doc.find_hidden_faces();
        println!("safe: {} faces in {:.2}s", safe.len(), t.elapsed().as_secs_f64());
        for mode in [NodrawMode::Smart, NodrawMode::Aggressive] {
            let t = std::time::Instant::now();
            let job = doc.auto_nodraw_job();
            let (found, st) = job.run(&mode.params().expect("params"));
            let union: HashSet<FaceRef> = found.iter().chain(safe.iter()).copied().collect();
            println!(
                "{}: {} faces ({} with safe) in {:.2}s; {} blockers, {} candidates, {} eyes",
                mode.id(),
                found.len(),
                union.len(),
                t.elapsed().as_secs_f64(),
                st.blockers,
                st.candidates,
                st.eyes
            );
        }
        let found = doc.find_auto_nodraw(NodrawMode::Smart);
        if !found.is_empty() {
            doc.apply_auto_nodraw(&found, NodrawMode::Smart).expect("apply");
            let snap = crate::limits::snapshot::MapSnapshot::capture(&doc);
            let t = std::time::Instant::now();
            let mut out = Vec::new();
            crate::limits::auto_nodraw::check_auto_nodraw(&snap, &mut out);
            let flagged: Vec<FaceRef> = out.first().map(|p| p.faces.clone()).unwrap_or_default();
            let ours = flagged.iter().filter(|f| found.contains(f)).count();
            println!(
                "live re-check after applying smart: {} faces flagged ({ours} set by smart) in {:.2}s",
                flagged.len(),
                t.elapsed().as_secs_f64()
            );
        }
    }
}