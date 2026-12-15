//! CSEET Deform mode, bake: turns a deformed prop into its own static model.
//!
//! The original model is read natively (mdl/vvd/vtx/phy, like Combine props), in its own local space.
//! It is sliced with the cut planes of hp_deform::plan_cuts (crack-free, attributes lerped per
//! corner), every vertex is moved by hp_deform::math (normals by the inverse-transpose Jacobian, so
//! hard edges and smoothing stay as authored), and the collision is cut into the same segments and
//! re-hulled per piece per segment. The result is a PropCreationRequest for the Combine props compile
//! path (SMD + QC, studiomdl, export). The model goes to models/cseet_deform/<orig>_<hash>.mdl.

use std::path::PathBuf;

use glam::DVec3;
use hp_app::runtime::PropCreationRequest;
use hp_deform::DeformParams;
use hp_deform::cuts::CutPlan;
use hp_deform::math::Prepared;
use hp_deform::params::KEY_MODEL;
use hp_deform::slice::{SliceMesh, SliceVertex};
use hp_editor::prop_export::{EditableCollision, PropDirectives, PropGeometry, PropOptions, PropTri};
use hp_editor::unprop::PropTransform;
use hp_fs::GameFs;

use super::{collision_pieces, int_key, model_material};

/// Most triangles a baked model may have (studiomdl MAXSTUDIOTRIANGLES).
pub const MAX_BAKE_TRIANGLES: usize = hp_deform::limits::MAX_STUDIO_TRIANGLES;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakeVertex {
    pub pos: DVec3,
    pub normal: DVec3,
    pub uv: [f64; 2],
}

impl SliceVertex for BakeVertex {
    fn pos(&self) -> DVec3 {
        self.pos
    }

    fn lerp(&self, o: &Self, t: f64, pos: DVec3) -> Self {
        BakeVertex {
            pos,
            normal: self.normal.lerp(o.normal, t).try_normalize().unwrap_or(self.normal),
            uv: [self.uv[0] + (o.uv[0] - self.uv[0]) * t, self.uv[1] + (o.uv[1] - self.uv[1]) * t],
        }
    }
}

/// The original model in its local space: indexed mesh (group = material), collision point sets.
#[derive(Clone, Debug, Default)]
pub struct DeformSource {
    pub model: String,
    pub mesh: SliceMesh<BakeVertex>,
    pub materials: Vec<String>,
    pub pieces: Vec<Vec<DVec3>>,
    pub surface: String,
    pub static_prop: bool,
    pub solid: bool,
}

impl DeformSource {
    pub fn triangles(&self) -> usize {
        self.mesh.tris.len()
    }

    /// Local bounds of the render mesh.
    pub fn bounds(&self) -> (DVec3, DVec3) {
        self.mesh.verts.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), v| (a.min(v.pos), b.max(v.pos)))
    }
}

/// Normalized `models/....mdl` path.
pub fn mdl_path(model: &str) -> String {
    let p = hp_mdl::normalize_material_name(model);
    if p.ends_with(".mdl") { p } else { format!("{p}.mdl") }
}

/// The original model of a prop (the `cseet_deform_model` key, else `model`).
pub fn original_model(entity: &hp_vmf::Entity) -> String {
    mdl_path(entity.get(KEY_MODEL).or_else(|| entity.get("model")).unwrap_or_default())
}

/// Reads a model in its own local space (skin and body of `entity`, collision from the .phy).
pub fn load_source(fs: &GameFs, model_path: &str, entity: &hp_vmf::Entity) -> Result<DeformSource, String> {
    let model_path = mdl_path(model_path);
    let mdl = fs.read(&model_path).ok_or_else(|| format!("{model_path} was not found in the game content"))?;
    let body = int_key(entity, "body").unwrap_or(0);
    let opts = hp_mdl::LoadOptions { body_groups: hp_mdl::BodyGroupSelect::Body(body), ..Default::default() };
    let model = hp_mdl::load_from(&model_path, |p| fs.read(p), &opts).map_err(|e| format!("{model_path}: {e}"))?;
    if model.bones.len() > 1 {
        return Err(format!(
            "{model_path} has {} bones: Deform mode bakes single-bone (static) models only",
            model.bones.len()
        ));
    }
    let skin = int_key(entity, "skin").unwrap_or(0) as usize;
    let static_prop = hp_mdl::read_header(&mdl).is_ok_and(|h| h.is_static_prop());
    let mut src = DeformSource {
        model: model_path.clone(),
        surface: model.surface_prop.clone(),
        static_prop,
        solid: entity.get("solid").is_none_or(|s| s.trim() != "0"),
        ..Default::default()
    };
    let f = |v: [f32; 3]| DVec3::new(f64::from(v[0]), f64::from(v[1]), f64::from(v[2]));
    for mesh in &model.meshes {
        let material = model_material(fs, &model, mesh.skin_ref, skin);
        if material.is_empty() {
            continue;
        }
        let group = match src.materials.iter().position(|m| *m == material) {
            Some(g) => g,
            None => {
                src.materials.push(material);
                src.materials.len() - 1
            }
        } as u32;
        let base = src.mesh.verts.len() as u32;
        src.mesh.verts.extend(mesh.vertices.iter().map(|v| BakeVertex {
            pos: f(v.pos),
            normal: f(v.normal).try_normalize().unwrap_or(DVec3::Z),
            uv: [f64::from(v.uv[0]), f64::from(v.uv[1])],
        }));
        for t in mesh.indices.chunks_exact(3) {
            if t.iter().all(|&i| (i as usize) < mesh.vertices.len()) {
                src.mesh.tris.push([t[0] as u32 + base, t[1] as u32 + base, t[2] as u32 + base]);
                src.mesh.groups.push(group);
            }
        }
    }
    if src.mesh.tris.is_empty() {
        return Err(format!("{model_path} has no triangle to deform"));
    }
    let identity = PropTransform { origin: DVec3::ZERO, rotation: glam::DMat3::IDENTITY, scale: 1.0 };
    src.pieces = fs
        .read(&hp_mdl::phy_path(&model_path))
        .and_then(|phy| hp_mdl::parse_phy_for_model(&phy, &mdl, hp_mdl::Pose::FirstSequence).ok())
        .map(|c| collision_pieces(&c, &identity))
        .unwrap_or_default();
    Ok(src)
}

/// How the collision of a bake was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BakeCollision {
    /// Each original piece cut per segment, deformed and re-hulled.
    Resliced,
    /// Pieces over the limit were merged into neighbours (hulls of the union).
    ResliceMerged,
    /// Original pieces deformed as wholes and re-hulled (the slab clip failed).
    Approximate,
    /// The model has no collision (or the prop is not solid).
    None,
}

impl BakeCollision {
    pub fn name(self) -> &'static str {
        match self {
            BakeCollision::Resliced => "resliced",
            BakeCollision::ResliceMerged => "resliced_merged",
            BakeCollision::Approximate => "approximate",
            BakeCollision::None => "none",
        }
    }
}

#[derive(Clone, Debug)]
pub struct BakePlan {
    pub creation: PropCreationRequest,
    /// Model path under models/ (no extension).
    pub model: String,
    pub original: String,
    pub hash: u64,
    pub plan: CutPlan,
    pub triangles_before: usize,
    pub triangles_after: usize,
    pub pieces_before: usize,
    pub pieces_after: usize,
    pub collision: BakeCollision,
    pub bounds_before: (DVec3, DVec3),
    pub bounds_after: (DVec3, DVec3),
    pub warnings: Vec<String>,
}

fn hull(points: &[DVec3]) -> Option<Vec<[DVec3; 3]>> {
    let h = EditableCollision::new(points.to_vec()).ok()?;
    let t = h.triangles().to_vec();
    (!t.is_empty()).then_some(t)
}

/// Sliced and deformed copy of a source mesh (or the source itself when `params` is None).
pub fn deformed_mesh(src: &DeformSource, params: Option<&DeformParams>) -> (SliceMesh<BakeVertex>, CutPlan) {
    let Some(params) = params else { return (src.mesh.clone(), CutPlan::default()) };
    let positions: Vec<DVec3> = src.mesh.verts.iter().map(|v| v.pos).collect();
    let plan = hp_deform::plan_cuts(params, &positions, &src.mesh.tris, 0);
    let mut mesh = hp_deform::cuts::slice_planned(&src.mesh, &plan);
    let prep = Prepared::new(params);
    for v in &mut mesh.verts {
        let (p, n, _) = prep.apply(v.pos, v.normal, v.normal.any_orthonormal_vector());
        v.pos = p;
        v.normal = n;
    }
    (mesh, plan)
}

/// Collision pieces a bake of `src` with `plan` makes: (pieces before, pieces after the per-segment
/// cut, pieces kept once merged down to `max_pieces`). Same cut as the bake, without hulling.
pub fn projected_pieces(src: &DeformSource, axis: DVec3, plan: &CutPlan, max_pieces: usize) -> (usize, usize, usize) {
    if !src.solid {
        return (0, 0, 0);
    }
    let hulls: Vec<Vec<[DVec3; 3]>> = src.pieces.iter().filter_map(|p| hull(p)).collect();
    let after = hp_deform::collision::segment_pieces(&hulls, axis, &plan.planes).len();
    (hulls.len(), after, after.min(max_pieces.max(1)))
}

/// Plans the bake of `entity` with `params` (None: the undeformed round-trip model of the gate).
/// `model_name` overrides the output path under models/ (no extension).
pub fn plan_bake(
    fs: &GameFs,
    entity: &hp_vmf::Entity,
    params: Option<&DeformParams>,
    destination: PathBuf,
    max_pieces: usize,
    model_name: Option<String>,
) -> Result<BakePlan, String> {
    let original = original_model(entity);
    let src = load_source(fs, &original, entity)?;
    let params = params.map(|p| p.clamped());
    let hash = params.as_ref().map_or(0, |p| p.bake_hash(&original));
    let model = model_name.unwrap_or_else(|| match &params {
        Some(p) => p.baked_model(&original),
        None => {
            let stem = original.trim_start_matches("models/").trim_end_matches(".mdl");
            format!("{}/{stem}_roundtrip", hp_deform::params::BAKE_FOLDER)
        }
    });
    let (mesh, plan) = deformed_mesh(&src, params.as_ref());
    let mut warnings = Vec::new();
    if mesh.tris.len() > MAX_BAKE_TRIANGLES {
        return Err(format!(
            "the deformed model would have {} triangles (studiomdl takes {MAX_BAKE_TRIANGLES}): raise the tolerance",
            mesh.tris.len()
        ));
    }
    if plan.over_budget {
        warnings.push(format!(
            "over the triangle budget ({}): the tolerance was raised to {:.1} degrees per segment",
            plan.budget, plan.effective_tolerance
        ));
    }
    if !src.static_prop {
        warnings.push(format!("{original} is not a $staticprop model: the baked copy is static"));
    }
    let tris: Vec<PropTri> = mesh
        .tris
        .iter()
        .zip(&mesh.groups)
        .map(|(t, g)| {
            let v = t.map(|i| mesh.verts[i as usize]);
            PropTri {
                material: src.materials.get(*g as usize).cloned().unwrap_or_default(),
                pos: v.map(|x| x.pos),
                normal: v.map(|x| x.normal),
                uv: v.map(|x| x.uv),
                disp: None,
            }
        })
        .collect();
    // Collision: per original piece, per segment between cut planes; deformed and re-hulled.
    let max_pieces = max_pieces.max(1);
    let hulls: Vec<Vec<[DVec3; 3]>> = if src.solid { src.pieces.iter().filter_map(|p| hull(p)).collect() } else { Vec::new() };
    let pieces_before = hulls.len();
    let (pieces, collision) = match &params {
        _ if hulls.is_empty() => (Vec::new(), BakeCollision::None),
        None => (hulls.clone(), BakeCollision::Resliced),
        Some(p) => {
            let prep = Prepared::new(p);
            let segs = hp_deform::collision::segment_pieces(&hulls, p.axis.unit(), &plan.planes);
            let segs: Vec<(usize, Vec<DVec3>)> =
                segs.into_iter().map(|(pi, _, pts)| (pi, pts.iter().map(|q| prep.point(*q)).collect())).collect();
            let mut kind = BakeCollision::Resliced;
            let mut out: Vec<Vec<DVec3>> = if segs.len() > max_pieces {
                kind = BakeCollision::ResliceMerged;
                warnings.push(format!(
                    "{} collision pieces merged to {max_pieces} ($maxconvexpieces): neighbouring segments share a hull",
                    segs.len()
                ));
                merge_segments(segs, max_pieces)
            } else {
                segs.into_iter().map(|(_, p)| p).collect()
            };
            if out.is_empty() {
                out = src.pieces.iter().map(|pts| pts.iter().map(|q| prep.point(*q)).collect()).collect();
                kind = BakeCollision::Approximate;
            }
            let hulled: Vec<Vec<[DVec3; 3]>> = out.iter().filter_map(|pts| hull(pts)).collect();
            (hulled, kind)
        }
    };
    let bounds_before = src.bounds();
    let bounds_after = mesh.verts.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), v| (a.min(v.pos), b.max(v.pos)));
    let pieces_after = pieces.len();
    let known = fs.surface_properties();
    let surface = if known.iter().any(|k| k.eq_ignore_ascii_case(&src.surface)) { src.surface.clone() } else { "default".to_owned() };
    let creation = PropCreationRequest {
        source_serial: 0,
        solid_ids: Vec::new(),
        geometry: PropGeometry { tris, disps: Vec::new(), pieces: pieces.clone(), origin: DVec3::ZERO },
        options: PropOptions { physics: false, static_prop: true, collision: !pieces.is_empty(), mass: 10.0 },
        directives: PropDirectives::default(),
        model: model.clone(),
        source_dir: hp_app::settings::Settings::cache_dir().join("propsrc").join("cseet_deform"),
        destination,
        surface_prop: surface,
        reuse_materials: true,
        lod: hp_app::settings::ModelLodSettings { enabled: false, ..Default::default() },
        generated: Vec::new(),
    };
    Ok(BakePlan {
        creation,
        model,
        original,
        hash,
        triangles_before: src.triangles(),
        triangles_after: mesh.tris.len(),
        plan,
        pieces_before,
        pieces_after,
        collision,
        bounds_before,
        bounds_after,
        warnings,
    })
}

/// Merges consecutive segments of the same original piece (they touch along the bend) until at most
/// `max` point sets are left; each piece keeps a share of the hulls in proportion to its segments.
pub fn merge_segments(segs: Vec<(usize, Vec<DVec3>)>, max: usize) -> Vec<Vec<DVec3>> {
    let max = max.max(1);
    let mut by_piece: std::collections::BTreeMap<usize, Vec<Vec<DVec3>>> = std::collections::BTreeMap::new();
    for (pi, pts) in segs {
        by_piece.entry(pi).or_default().push(pts);
    }
    let total: usize = by_piece.values().map(Vec::len).sum();
    if total <= max {
        return by_piece.into_values().flatten().collect();
    }
    if by_piece.len() >= max {
        // Fewer hulls than pieces: one hull per piece, then whole pieces merged by position.
        let whole: Vec<Vec<Vec<DVec3>>> = by_piece.into_values().map(|s| vec![s.into_iter().flatten().collect()]).collect();
        return super::combine::reduce_pieces(whole, max);
    }
    let mut share: Vec<usize> = by_piece.values().map(|s| ((s.len() * max) / total).max(1)).collect();
    while share.iter().sum::<usize>() > max {
        if let Some(m) = share.iter_mut().filter(|x| **x > 1).max_by_key(|x| **x) {
            *m -= 1;
        } else {
            break;
        }
    }
    let mut out = Vec::new();
    for (s, groups) in by_piece.into_values().zip(share) {
        let per = s.len().div_ceil(groups.max(1));
        for chunk in s.chunks(per.max(1)) {
            out.push(chunk.iter().flatten().copied().collect());
        }
    }
    out
}

/// Counts and bounds of a compiled model (the round-trip gate compares them with the source).
#[derive(Clone, Debug, PartialEq)]
pub struct ModelStats {
    pub vertices: usize,
    pub triangles: usize,
    pub bounds: (DVec3, DVec3),
    pub materials: Vec<String>,
}

pub fn model_stats(fs: &GameFs, model_path: &str) -> Result<ModelStats, String> {
    let path = mdl_path(model_path);
    let model = hp_mdl::load_from(&path, |p| fs.read(p), &hp_mdl::LoadOptions::default()).map_err(|e| format!("{path}: {e}"))?;
    let mut lo = DVec3::INFINITY;
    let mut hi = DVec3::NEG_INFINITY;
    let mut vertices = 0;
    let mut triangles = 0;
    for m in &model.meshes {
        vertices += m.vertices.len();
        triangles += m.indices.len() / 3;
        for v in &m.vertices {
            let p = DVec3::new(f64::from(v.pos[0]), f64::from(v.pos[1]), f64::from(v.pos[2]));
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    let materials = (0..model.meshes.len()).map(|i| model_material(fs, &model, model.meshes[i].skin_ref, 0)).collect();
    Ok(ModelStats { vertices, triangles, bounds: (lo, hi), materials })
}

/// Mounts one extra content folder on top of a file system (to read a model just compiled there).
pub fn with_folder(fs: &GameFs, folder: &std::path::Path) -> Result<GameFs, String> {
    let _ = fs;
    hp_fs::GameFs::from_source_mounts(
        None,
        None,
        &[hp_fs::SourceMount {
            kind: hp_fs::SourceMountKind::Dir,
            label: "Deform bake output".into(),
            path: folder.to_path_buf(),
            enabled: true,
            origin: hp_fs::SourceOrigin::Custom,
        }],
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plank() -> DeformSource {
        // 4 x 100 x 2 box along y, one material, hard edges (own vertices per face).
        let c = |x: f64, y: f64, z: f64| DVec3::new(x * 2.0, y * 50.0, z);
        let faces = [
            ([c(-1., -1., 0.), c(1., -1., 0.), c(1., -1., 2.), c(-1., -1., 2.)], DVec3::NEG_Y),
            ([c(-1., 1., 0.), c(-1., 1., 2.), c(1., 1., 2.), c(1., 1., 0.)], DVec3::Y),
            ([c(-1., -1., 0.), c(-1., 1., 0.), c(1., 1., 0.), c(1., -1., 0.)], DVec3::NEG_Z),
            ([c(1., -1., 0.), c(1., 1., 0.), c(1., 1., 2.), c(1., -1., 2.)], DVec3::X),
            ([c(1., -1., 2.), c(1., 1., 2.), c(-1., 1., 2.), c(-1., -1., 2.)], DVec3::Z),
            ([c(-1., -1., 2.), c(-1., 1., 2.), c(-1., 1., 0.), c(-1., -1., 0.)], DVec3::NEG_X),
        ];
        let mut src = DeformSource { materials: vec!["wood/plank".into()], solid: true, static_prop: true, ..Default::default() };
        for (f, n) in faces {
            let b = src.mesh.verts.len() as u32;
            for (i, p) in f.iter().enumerate() {
                src.mesh.verts.push(BakeVertex { pos: *p, normal: n, uv: [f64::from(i as u8 & 1), f64::from(i as u8 >> 1)] });
            }
            src.mesh.tris.push([b, b + 1, b + 2]);
            src.mesh.tris.push([b, b + 2, b + 3]);
            src.mesh.groups.extend([0, 0]);
        }
        src
    }

    #[test]
    fn merged_collision_keeps_neighbouring_segments_together() {
        let seg = |pi: usize, y: f64| (pi, vec![DVec3::new(0.0, y, 0.0), DVec3::new(1.0, y + 1.0, 1.0)]);
        let segs: Vec<_> = (0..3).flat_map(|pi| (0..14).map(move |s| seg(pi, f64::from(s as u8)))).collect();
        let out = merge_segments(segs, 20);
        assert!(out.len() <= 20 && out.len() >= 15, "{}", out.len());
        // Each merged set spans consecutive segments only (no hull across the bend's inside).
        for pts in &out {
            let ys: Vec<f64> = pts.iter().map(|p| p.y).collect();
            let span = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max) - ys.iter().copied().fold(f64::INFINITY, f64::min);
            assert!(span <= 3.0 + 1e-9, "span {span}");
        }
        assert_eq!(merge_segments(vec![seg(0, 0.0), seg(1, 0.0)], 20).len(), 2);
    }

    #[test]
    fn bend_90_keeps_hard_edges_and_moves_normals_with_the_surface() {
        let src = plank();
        let params = DeformParams {
            axis: hp_deform::Axis::Y,
            bend_axis: hp_deform::Axis::X,
            lo: -25.0,
            hi: 25.0,
            bend: 90.0,
            sagitta: 0.0,
            ..Default::default()
        };
        let (mesh, plan) = deformed_mesh(&src, Some(&params));
        assert_eq!(plan.segments, 12);
        assert!(mesh.tris.len() > src.mesh.tris.len());
        // Every triangle's normal (from its corners) agrees with its winding: nothing flipped.
        for t in &mesh.tris {
            let p = t.map(|i| mesh.verts[i as usize].pos);
            let face = (p[1] - p[0]).cross(p[2] - p[0]);
            if face.length() < 1e-9 {
                continue;
            }
            for i in t {
                assert!(mesh.verts[*i as usize].normal.dot(face.normalize()) > 0.99, "flat faces keep flat normals");
            }
        }
        // The far end now faces +x.
        let end: Vec<_> = mesh.verts.iter().filter(|v| v.normal.x > 0.999).collect();
        assert!(!end.is_empty());
    }
}

/// Placement checks: the bake against the live preview in world space, with real stock models when
/// the game content and the bake test output are on this PC.
#[cfg(test)]
mod placement_tests {
    use super::*;
    use glam::DQuat;

    /// Same plank as `tests::plank`, but lying flat (4 x 100 x 2 along y, bottom at z = 0).
    fn flat_plank() -> DeformSource {
        let mut src = DeformSource { materials: vec!["wood/plank".into()], solid: true, static_prop: true, ..Default::default() };
        // Several rings along y so the original has vertices in the unbent part too.
        for k in 0..=10u32 {
            let y = -50.0 + f64::from(k) * 10.0;
            for (x, z) in [(-2.0, 0.0), (2.0, 0.0), (2.0, 2.0), (-2.0, 2.0)] {
                let p = DVec3::new(x, y, z);
                src.mesh.verts.push(BakeVertex { pos: p, normal: DVec3::new(x, 0.0, z - 1.0).normalize(), uv: [0.0, y / 100.0] });
            }
        }
        for k in 0..10u32 {
            for s in 0..4u32 {
                let (a, b) = (k * 4 + s, k * 4 + (s + 1) % 4);
                let (c, d) = (a + 4, b + 4);
                src.mesh.tris.push([a, b, d]);
                src.mesh.tris.push([a, d, c]);
                src.mesh.groups.extend([0, 0]);
            }
        }
        src
    }

    /// World position of a model-space point for a prop at `origin` with `angles` (as the renderer
    /// and the engine place a prop_static).
    fn world(origin: DVec3, angles: DVec3, p: DVec3) -> DVec3 {
        origin + hp_geom::angles_to_quat(angles) * p
    }

    /// The baked mesh (CPU slice + deform, written to the SMD) lands on the preview (the same sliced
    /// mesh moved by the deform the shader runs) in world space, and the part before the range does
    /// not move at all from where the original prop was placed.
    #[test]
    fn baked_mesh_matches_the_preview_in_world_space_and_the_unbent_part_stays() {
        let src = flat_plank();
        let (min, max) = src.bounds();
        let origin = DVec3::new(400.0, -32.0, 48.0);
        let angles = DVec3::new(0.0, 30.0, 0.0);
        for bend_axis in [hp_deform::Axis::X, hp_deform::Axis::Z] {
            for twist in [0.0, 90.0] {
                let mut p = DeformParams::for_bounds(min, max);
                p.bend_axis = bend_axis;
                p.center_on_bend_axis(min, max);
                p.set_range_fraction(min, max, 0.25, 0.75);
                p.bend = 90.0;
                p.twist = twist;
                p.ensure_twist_pivot(min, max);
                let (baked, plan) = deformed_mesh(&src, Some(&p));
                // The preview: the undeformed slice the renderer uploads, moved by the deform.
                let undeformed = hp_deform::cuts::slice_planned(&src.mesh, &plan);
                assert_eq!(undeformed.verts.len(), baked.verts.len());
                let prep = Prepared::new(&p);
                let lo_world = p.center.y + p.lo;
                for (u, b) in undeformed.verts.iter().zip(&baked.verts) {
                    let preview = world(origin, angles, prep.point(u.pos));
                    let bake = world(origin, angles, b.pos);
                    assert!((preview - bake).length() < 1e-9, "{bend_axis:?} twist {twist}: preview {preview} baked {bake}");
                    if u.pos.y < lo_world - 1e-9 {
                        let placed = world(origin, angles, u.pos);
                        assert!((bake - placed).length() < 1e-9, "unbent part moved: {placed} -> {bake}");
                    }
                }
                // The neutral line is inside the model: the middle of the plank keeps its length
                // through the bend (arc length = range length), whatever the bend axis.
                let b = bend_axis.index();
                assert!((p.center[b] - (min[b] + max[b]) * 0.5).abs() < 1e-9, "{bend_axis:?}: neutral line at {}", p.center[b]);
            }
        }
    }

    /// A flat plank bent up (bend axis Z) used to turn about its bottom face; it turns about its
    /// middle now, so the bent part's mid-surface follows a circle of radius length / angle.
    #[test]
    fn bend_along_z_turns_about_the_middle_of_the_model() {
        let src = flat_plank();
        let (min, max) = src.bounds();
        let mut p = DeformParams::for_bounds(min, max);
        assert_eq!(p.bend_axis, hp_deform::Axis::Z, "the thinnest side of a flat plank is Z");
        assert!((p.center.z - 1.0).abs() < 1e-12, "neutral line through the middle, not the bottom: {}", p.center);
        p.set_range_fraction(min, max, 0.25, 0.75);
        p.bend = 90.0;
        let prep = Prepared::new(&p);
        // The far end of the mid-surface: one radius up and one radius along, plus the straight rest.
        let r = 50.0 / std::f64::consts::FRAC_PI_2;
        let end = prep.point(DVec3::new(0.0, 50.0, 1.0));
        assert!((end - DVec3::new(0.0, -25.0 + r, 1.0 + r + 25.0)).length() < 1e-9, "{end}");
        // The near end does not move.
        assert_eq!(prep.point(DVec3::new(2.0, -50.0, 0.0)), DVec3::new(2.0, -50.0, 0.0));
    }

    /// The SMD writer turns points by -90 degrees about Z, studiomdl turns $staticprop SMDs by +90:
    /// a baked vertex ends up in the model exactly where the deform put it.
    #[test]
    fn smd_rotation_cancels_the_staticprop_turn() {
        let p = DVec3::new(3.0, 7.0, -2.0);
        let tri = PropTri { material: "m".into(), pos: [p; 3], normal: [DVec3::X; 3], uv: [[0.0; 2]; 3], disp: None };
        let smd = hp_editor::prop_export::smd_text(&[tri]);
        let line = smd.lines().find(|l| l.starts_with("0 ") && l.split_whitespace().count() == 9).unwrap();
        let v: Vec<f64> = line.split_whitespace().skip(1).take(3).map(|x| x.parse().unwrap()).collect();
        let studiomdl = DQuat::from_rotation_z(std::f64::consts::FRAC_PI_2) * DVec3::new(v[0], v[1], v[2]);
        assert!((studiomdl - p).length() < 1e-3, "{studiomdl}");
    }

    fn real_fs() -> Option<GameFs> {
        use hp_fs::{SourceMount, SourceMountKind, SourceOrigin};
        let hl2 = std::path::Path::new(r"C:\SteamLibrary\steamapps\common\Half-Life 2\hl2");
        let out = std::path::Path::new(r"E:\SourceDev\CSEET\tests\deform\game");
        if !hl2.join("hl2_misc_dir.vpk").is_file() || !out.is_dir() {
            return None;
        }
        let m = |kind, path: std::path::PathBuf| SourceMount { kind, label: "test".into(), path, enabled: true, origin: SourceOrigin::Custom };
        GameFs::from_source_mounts(None, None, &[m(SourceMountKind::Dir, out.to_path_buf()), m(SourceMountKind::Vpk, hl2.join("hl2_misc_dir.vpk"))]).ok()
    }

    /// Models baked by studiomdl (tests/deform) hold exactly the CPU deform of the original.
    #[test]
    fn compiled_bakes_of_stock_models_match_the_cpu_deform() {
        let Some(fs) = real_fs() else {
            eprintln!("skipping: HL2 content or the deform test bakes are not on this PC");
            return;
        };
        let cases = [
            (
                "models/props_pipes/pipe01_straight01_long.mdl",
                "models/cseet_deform/props_pipes/pipe01_straight01_long_04b428d9.mdl",
                "v1 axis=y bend_axis=+x center=0.000050067901611328125,0.000049591064453125,-1.982699990272522 lo=-11.813674926757813 hi=11.813674926757813 scale=1,1,1 taper=0 bend=90 tol=7.5 sag=0.25",
            ),
            (
                "models/props_debris/wood_board04a.mdl",
                "models/cseet_deform/props_debris/wood_board04a_d66aaf47.mdl",
                "v1 axis=z bend_axis=+x center=0,0,-32 lo=16 hi=48 scale=1,1,1 taper=0 bend=90 tol=7.5 sag=0.25",
            ),
        ];
        for (orig, baked, kv) in cases {
            if fs.read(baked).is_none() {
                eprintln!("skipping {baked}: not baked on this PC");
                continue;
            }
            let src = load_source(&fs, orig, &hp_vmf::Entity::default()).unwrap();
            let p = DeformParams::from_kv(kv).unwrap();
            let (mesh, _) = deformed_mesh(&src, Some(&p));
            let cpu = mesh.verts.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), v| (a.min(v.pos), b.max(v.pos)));
            let st = model_stats(&fs, baked).unwrap();
            let err = (st.bounds.0 - cpu.0).abs().max_element().max((st.bounds.1 - cpu.1).abs().max_element());
            assert!(err < 0.01, "{baked}: compiled {:?} vs CPU {cpu:?}", st.bounds);
        }
    }
}