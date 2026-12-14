//! CSEET Deform mode, editor side.
//!
//! A prop whose `cseet_deform` block is set (and that still uses its original model) is drawn from a
//! *sliced* copy of its model: the cut planes come from hp_deform::plan_cuts (angle budget, sagitta,
//! reused loops). The slices are uploaded undeformed, once per cut layout; the vertex shader applies
//! the deform from a per-instance block (Renderer::set_model_deforms), so dragging a value only
//! changes that block until the cut count changes. The CPU runs the same deform (hp_deform::math)
//! for picking and bounds (selection boxes, 2D views, culling).

use std::sync::Arc;

use ahash::{AHashMap, AHashSet};
use glam::{DVec3, Vec3};
use hp_deform::DeformParams;
use hp_deform::cuts::CutPlan;
use hp_deform::math::Prepared;
use hp_deform::params::{KEY, KEY_MODEL};
use hp_deform::slice::{SliceMesh, SliceVertex};
use hp_render::{ModelDeform, ModelId, ModelPart, Renderer, Vertex};
use hp_vmf::Id;

use crate::AssetManager;
use crate::entities::entity_object;
use crate::pick::{TriBvh, parts_triangles};
use crate::material::MatKind;

/// Normalized model path for comparisons.
pub(crate) fn same_model(a: &str, b: &str) -> bool {
    let n = |s: &str| s.trim().replace('\\', "/").to_ascii_lowercase();
    n(a) == n(b)
}

/// The deform to preview on an entity: its block parses, it changes something, and the entity still
/// uses its original model (after a bake the model is the deformed copy and draws as it is).
pub(crate) fn entity_deform(e: &hp_vmf::Entity) -> Option<DeformParams> {
    let p = DeformParams::from_kv(e.get(KEY)?)?;
    if let Some(orig) = e.get(KEY_MODEL)
        && !same_model(orig, e.get("model").unwrap_or_default())
    {
        return None;
    }
    (!p.is_identity()).then_some(p)
}

/// A vertex of the preview slicer (render vertex in f64).
#[derive(Clone, Copy, Debug)]
pub(crate) struct PV {
    pub pos: DVec3,
    pub normal: DVec3,
    pub uv: [f64; 2],
    pub alpha: f64,
    pub tangent: [f64; 4],
}

impl SliceVertex for PV {
    fn pos(&self) -> DVec3 {
        self.pos
    }

    fn lerp(&self, o: &Self, t: f64, pos: DVec3) -> Self {
        let l = |a: f64, b: f64| a + (b - a) * t;
        let n = self.normal.lerp(o.normal, t).try_normalize().unwrap_or(self.normal);
        let tv = DVec3::new(self.tangent[0], self.tangent[1], self.tangent[2])
            .lerp(DVec3::new(o.tangent[0], o.tangent[1], o.tangent[2]), t)
            .try_normalize()
            .unwrap_or(DVec3::X);
        PV {
            pos,
            normal: n,
            uv: [l(self.uv[0], o.uv[0]), l(self.uv[1], o.uv[1])],
            alpha: l(self.alpha, o.alpha),
            tangent: [tv.x, tv.y, tv.z, self.tangent[3]],
        }
    }
}

/// Key of an uploaded sliced model: model data key, skin, cut signature.
pub(crate) type SliceKey = (String, u32, u64);

pub(crate) struct SlicedModel {
    pub id: Option<ModelId>,
    /// Undeformed sliced parts (CPU copy, for picking and bounds).
    pub parts: Vec<(Vec<Vertex>, Vec<u32>)>,
    pub triangles: usize,
}

/// What the preview of one entity currently shows.
#[derive(Clone, Debug)]
pub(crate) struct EntDeform {
    pub data_key: String,
    pub params: DeformParams,
    pub key: SliceKey,
    pub plan: CutPlan,
    pub triangles: usize,
    pub bounds: (DVec3, DVec3),
    pub pick: Arc<TriBvh>,
}

#[derive(Default)]
pub(crate) struct DeformSync {
    pub models: AHashMap<SliceKey, SlicedModel>,
    pub ents: AHashMap<Id, EntDeform>,
    pub overrides: AHashMap<Id, DeformParams>,
    pub dirty: Vec<Id>,
    /// Model data kept while a deformed prop uses it (the scene drops CPU meshes after upload).
    pub sources: AHashMap<String, Arc<crate::models::PreparedModel>>,
    /// Props waiting for their model data to load (realized again once it is ready).
    pub waiting: AHashMap<Id, String>,
}

fn to_pv(v: &Vertex, t: Option<&[f32; 4]>) -> PV {
    let f = |x: f32| f64::from(x);
    PV {
        pos: DVec3::new(f(v.pos[0]), f(v.pos[1]), f(v.pos[2])),
        normal: DVec3::new(f(v.normal[0]), f(v.normal[1]), f(v.normal[2])),
        uv: [f(v.uv[0]), f(v.uv[1])],
        alpha: f(v.alpha),
        tangent: t.map_or([1.0, 0.0, 0.0, 1.0], |t| [f(t[0]), f(t[1]), f(t[2]), f(t[3])]),
    }
}

fn from_pv(p: &PV) -> (Vertex, [f32; 4]) {
    (
        Vertex {
            pos: [p.pos.x as f32, p.pos.y as f32, p.pos.z as f32],
            normal: [p.normal.x as f32, p.normal.y as f32, p.normal.z as f32],
            uv: [p.uv[0] as f32, p.uv[1] as f32],
            alpha: p.alpha as f32,
        },
        [p.tangent[0] as f32, p.tangent[1] as f32, p.tangent[2] as f32, p.tangent[3] as f32],
    )
}

/// Sliced part: vertices, indices, tangents.
pub(crate) type SlicedPart = (Vec<Vertex>, Vec<u32>, Vec<[f32; 4]>);

/// Slices parts (vertices, indices, tangents) with the planes of `plan`, all parts together so the
/// cuts agree across material borders.
pub(crate) fn slice_parts(parts: &[(&[Vertex], &[u32], &[[f32; 4]])], _params: &DeformParams, plan: &CutPlan) -> Vec<SlicedPart> {
    let mut mesh: SliceMesh<PV> = SliceMesh::default();
    for (gi, (verts, idx, tans)) in parts.iter().enumerate() {
        let base = mesh.verts.len() as u32;
        mesh.verts.extend(verts.iter().enumerate().map(|(i, v)| to_pv(v, tans.get(i))));
        for t in idx.chunks_exact(3) {
            if t.iter().all(|&i| (i as usize) < verts.len()) {
                mesh.tris.push([t[0] + base, t[1] + base, t[2] + base]);
                mesh.groups.push(gi as u32);
            }
        }
    }
    let sliced = hp_deform::cuts::slice_planned(&mesh, plan);
    let mut out: Vec<SlicedPart> = vec![(Vec::new(), Vec::new(), Vec::new()); parts.len()];
    let mut remap: Vec<AHashMap<u32, u32>> = vec![AHashMap::new(); parts.len()];
    for (t, g) in sliced.tris.iter().zip(&sliced.groups) {
        let g = *g as usize;
        let (verts, idx, tans) = &mut out[g];
        for &i in t {
            let n = *remap[g].entry(i).or_insert_with(|| {
                let (v, tan) = from_pv(&sliced.verts[i as usize]);
                verts.push(v);
                tans.push(tan);
                (verts.len() - 1) as u32
            });
            idx.push(n);
        }
    }
    out
}

/// Deformed copy of sliced parts (CPU): bounds and the picking BVH.
pub(crate) fn deformed_pick(parts: &[(Vec<Vertex>, Vec<u32>)], params: &DeformParams) -> ((DVec3, DVec3), Arc<TriBvh>) {
    let prep = Prepared::new(params);
    let mut lo = DVec3::INFINITY;
    let mut hi = DVec3::NEG_INFINITY;
    let moved: Vec<(Vec<Vertex>, &[u32])> = parts
        .iter()
        .map(|(verts, idx)| {
            let v2 = verts
                .iter()
                .map(|v| {
                    let p = DVec3::new(f64::from(v.pos[0]), f64::from(v.pos[1]), f64::from(v.pos[2]));
                    let n = DVec3::new(f64::from(v.normal[0]), f64::from(v.normal[1]), f64::from(v.normal[2]));
                    let (q, n2, _) = prep.apply(p, n, n.any_orthonormal_vector());
                    lo = lo.min(q);
                    hi = hi.max(q);
                    Vertex { pos: q.as_vec3().to_array(), normal: n2.as_vec3().to_array(), ..*v }
                })
                .collect();
            (v2, idx.as_slice())
        })
        .collect();
    let tris = parts_triangles(moved.iter().map(|(v, i)| (v.as_slice(), *i)));
    let bounds = if lo.cmple(hi).all() { (lo, hi) } else { (DVec3::ZERO, DVec3::ZERO) };
    (bounds, Arc::new(TriBvh::build(tris)))
}

impl AssetManager {
    /// Swaps an entity's model for its sliced deform preview when it has a deform. Returns the model
    /// to draw.
    pub(crate) fn apply_deform(
        &mut self,
        renderer: &mut Renderer,
        id: Id,
        desc: &crate::entities::EntityDesc,
        model: Option<ModelId>,
    ) -> Option<ModelId> {
        let (Some(params), Some((path, skin)), Some(_)) = (desc.deform, desc.model.as_ref(), model) else {
            self.deform.ents.remove(&id);
            return model;
        };
        // The same data the renderer draws (static props use the first sequence pose key).
        let data_key = crate::models::model_data_key(path, desc.anim.as_deref());
        let data = match self.deform.sources.get(&data_key) {
            Some(d) => Some(d.clone()),
            None => self.model_data(&data_key),
        };
        let Some(data) = data else {
            self.deform.ents.remove(&id);
            self.deform.waiting.insert(id, data_key);
            return model;
        };
        self.deform.waiting.remove(&id);
        self.deform.sources.insert(data_key.clone(), data.clone());
        let skin = if (*skin as usize) < data.skin_count() { *skin } else { 0 };
        let positions: Vec<DVec3> =
            data.parts.iter().flat_map(|p| p.vertices.iter().map(|v| Vec3::from(v.pos).as_dvec3())).collect();
        let mut tris: Vec<[u32; 3]> = Vec::new();
        let mut base = 0u32;
        for p in &data.parts {
            tris.extend(p.indices.chunks_exact(3).map(|t| [t[0] + base, t[1] + base, t[2] + base]));
            base += p.vertices.len() as u32;
        }
        let plan = hp_deform::plan_cuts(&params, &positions, &tris, 0);
        let key: SliceKey = (path.clone(), skin, plan.signature() ^ (params.axis.index() as u64).rotate_left(61));
        if !self.deform.models.contains_key(&key) {
            let parts: Vec<(&[Vertex], &[u32], &[[f32; 4]])> = data
                .parts
                .iter()
                .map(|p| (p.vertices.as_slice(), p.indices.as_slice(), p.tangents.as_slice()))
                .collect();
            let sliced = slice_parts(&parts, &params, &plan);
            let render_parts: Vec<ModelPart> = sliced
                .iter()
                .zip(&data.parts)
                .map(|((v, i, t), p)| {
                    let name = data.part_material(skin as usize, p.skin_ref).to_owned();
                    ModelPart {
                        material: self.asset_material(&name, MatKind::Model),
                        vertices: v.clone(),
                        indices: i.clone(),
                        tangents: if p.tangents.is_empty() { Vec::new() } else { t.clone() },
                    }
                })
                .collect();
            let triangles = render_parts.iter().map(|p| p.indices.len() / 3).sum();
            let id = (!render_parts.is_empty()).then(|| renderer.create_model(&render_parts));
            let cpu = sliced.into_iter().map(|(v, i, _)| (v, i)).collect();
            self.deform.models.insert(key.clone(), SlicedModel { id, parts: cpu, triangles });
        }
        let Some(sm) = self.deform.models.get(&key) else { return model };
        let Some(preview) = sm.id else {
            self.deform.ents.remove(&id);
            return model;
        };
        let reuse =
            self.deform.ents.get(&id).filter(|e| e.key == key && e.params == params).map(|e| (e.bounds, e.pick.clone()));
        let (bounds, pick) = reuse.unwrap_or_else(|| deformed_pick(&sm.parts, &params));
        let triangles = sm.triangles;
        self.deform.ents.insert(id, EntDeform { data_key, params, key, plan, triangles, bounds, pick });
        Some(preview)
    }

    /// Per-instance deform blocks for the renderer; GPU models no entity uses any more are freed.
    pub(crate) fn sync_deform_instances(&mut self, renderer: &mut Renderer) {
        let paths: AHashSet<String> = self.deform.ents.values().map(|e| e.data_key.clone()).collect();
        self.deform.sources.retain(|k, _| paths.contains(k));
        let used: AHashSet<&SliceKey> = self.deform.ents.values().map(|e| &e.key).collect();
        let unused: Vec<SliceKey> = self.deform.models.keys().filter(|k| !used.contains(k)).cloned().collect();
        for k in unused {
            if let Some(m) = self.deform.models.remove(&k)
                && let Some(id) = m.id
            {
                renderer.destroy_model(id);
            }
        }
        let list: Vec<(u32, ModelDeform)> = self
            .deform
            .ents
            .iter()
            .filter(|(id, _)| self.scene.ents.contains_key(id))
            .map(|(id, e)| {
                let b = (e.bounds.0.as_vec3().to_array(), e.bounds.1.as_vec3().to_array());
                (entity_object(*id), ModelDeform { block: e.params.gpu(), bounds: Some(b) })
            })
            .collect();
        renderer.set_model_deforms(&list);
    }

    /// Props whose model data finished loading are realized again.
    pub(crate) fn deform_ready(&mut self) {
        if self.deform.waiting.is_empty() {
            return;
        }
        let ready: Vec<Id> = self
            .deform
            .waiting
            .iter()
            .filter(|(_, k)| matches!(self.models.map.get(k.as_str()), Some(crate::models::ModelEntry::Ready(_))))
            .map(|(id, _)| *id)
            .collect();
        for id in ready {
            if let Some(key) = self.deform.waiting.remove(&id)
                && let Some(crate::models::ModelEntry::Ready(m)) = self.models.map.get(key.as_str())
            {
                self.deform.sources.insert(key, m.clone());
            }
            self.deform.dirty.push(id);
        }
    }

    /// Live preview of a deform without touching the document (gizmo drags); None ends it.
    pub(crate) fn set_deform_preview_impl(&mut self, id: Id, params: Option<DeformParams>) {
        match params {
            Some(p) => {
                if self.deform.overrides.insert(id, p.clamped()) == Some(p.clamped()) {
                    return;
                }
            }
            None => {
                if self.deform.overrides.remove(&id).is_none() {
                    return;
                }
            }
        }
        self.deform.dirty.push(id);
    }

    pub(crate) fn deform_preview_info_impl(&self, id: Id) -> Option<hp_deform::PreviewInfo> {
        let e = self.deform.ents.get(&id)?;
        Some(hp_deform::PreviewInfo {
            params: Some(e.params),
            triangles_before: e.plan.triangles,
            triangles_after: e.triangles,
            estimate: e.plan.estimate,
            budget: e.plan.budget,
            over_budget: e.plan.over_budget,
            segments: e.plan.segments,
            planes: e.plan.planes.len(),
            cross_planes: e.plan.cross_planes.len(),
            tolerance: e.params.tolerance,
            reused_loops: e.plan.reused,
            effective_tolerance: e.plan.effective_tolerance,
            reason: e.plan.reason.to_owned(),
            bounds: Some((e.bounds.0.to_array(), e.bounds.1.to_array())),
        })
    }

    /// Deformed local bounds of an entity whose preview matches its current deform.
    pub(crate) fn deform_local_bounds(&self, e: &hp_vmf::Entity) -> Option<(DVec3, DVec3)> {
        let d = self.deform.ents.get(&e.id)?;
        let want = self.deform.overrides.get(&e.id).copied().or_else(|| entity_deform(e))?;
        (want == d.params).then_some(d.bounds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad_strip() -> (Vec<Vertex>, Vec<u32>) {
        // A 4 x 100 plank in the XY plane, one quad.
        let v = |x: f32, y: f32, u: f32, w: f32| Vertex { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [u, w], alpha: 1.0 };
        (vec![v(-2.0, -50.0, 0.0, 0.0), v(2.0, -50.0, 1.0, 0.0), v(2.0, 50.0, 1.0, 1.0), v(-2.0, 50.0, 0.0, 1.0)], vec![0, 1, 2, 0, 2, 3])
    }

    #[test]
    fn slicing_a_plank_for_a_90_degree_bend_and_picking_the_bent_copy() {
        let (v, i) = quad_strip();
        let params = DeformParams {
            axis: hp_deform::Axis::Y,
            bend_axis: hp_deform::Axis::X,
            lo: -25.0,
            hi: 25.0,
            bend: 90.0,
            sagitta: 0.0,
            ..Default::default()
        };
        let pos: Vec<DVec3> = v.iter().map(|x| Vec3::from(x.pos).as_dvec3()).collect();
        let plan = hp_deform::plan_cuts(&params, &pos, &[[0, 1, 2], [0, 2, 3]], 0);
        assert_eq!(plan.planes.len(), 13);
        let sliced = slice_parts(&[(v.as_slice(), i.as_slice(), &[][..])], &params, &plan);
        assert_eq!(sliced.len(), 1);
        // The diagonal quad: every plane splits both triangles; at least 2 triangles per strip.
        assert!(sliced[0].1.len() / 3 >= 28);
        // UVs follow the cut: v at y = 0 is 0.5.
        assert!(sliced[0].0.iter().any(|x| x.pos[1] == 0.0 && (x.uv[1] - 0.5).abs() < 1e-6));
        let parts = vec![(sliced[0].0.clone(), sliced[0].1.clone())];
        let ((lo, hi), bvh) = deformed_pick(&parts, &params);
        // The end past hi turned 90 degrees: it now runs along +x.
        assert!(hi.x > 40.0, "{lo} {hi}");
        let r = 50.0 / std::f64::consts::FRAC_PI_2;
        // A ray down onto the bent end hits; the old straight end is empty now.
        let hit = bvh.ray(DVec3::new(r + 10.0, -25.0 + r, 10.0), DVec3::NEG_Z);
        assert!(hit.is_some());
        assert!(bvh.ray(DVec3::new(0.0, 45.0, 10.0), DVec3::NEG_Z).is_none());
    }
}
