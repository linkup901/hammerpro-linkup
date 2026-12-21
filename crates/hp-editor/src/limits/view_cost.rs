//! CSEET: in-game performance budget estimates for one camera position, and a heatmap of the map.
//!
//! The scene is read once from a [`MapSnapshot`] (the same snapshot the live checks use) plus what the mounted
//! content says about models (triangles, LODs, meshes, radius, materials) and materials (texture bytes). A view
//! estimate then counts, from one eye position, what the engine would draw:
//!
//! - world faces and triangles: faces in front of the eye (Source culls back-facing brush faces), inside the
//!   view cone, nearer than the far plane (`env_fog_controller` farz), and in the eye's PVS when a compiled BSP
//!   with visibility is known (else frustum and distance only);
//! - static props and their triangles, with the LOD chosen by distance (see [`lod_for`]);
//! - dynamic and physics props;
//! - draw calls: one per unique world material plus one per mesh of each visible prop (SDK 2013 does not instance
//!   props);
//! - texture memory of the unique visible materials (base texture size, DXT1/DXT5, plus mipmaps);
//! - switchable (named) and dynamic lights whose range reaches the view, and particle systems in range.
//!
//! Nothing here is game specific. The numbers are estimates meant to rank spots and catch regressions; the
//! defaults of [`Thresholds`] are documented in docs/en/features/budget.md.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glam::DVec3;

use super::portals::BspVis;
use super::snapshot::MapSnapshot;
use crate::selection::ObjRef;

/// One metric of the view estimate that has thresholds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Metric {
    WorldTris,
    StaticProps,
    PropTris,
    DynamicProps,
    DrawCalls,
    TextureMb,
    Lights,
    Particles,
}

impl Metric {
    pub const ALL: [Metric; 8] = [
        Metric::WorldTris,
        Metric::StaticProps,
        Metric::PropTris,
        Metric::DynamicProps,
        Metric::DrawCalls,
        Metric::TextureMb,
        Metric::Lights,
        Metric::Particles,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Metric::WorldTris => "world_tris",
            Metric::StaticProps => "static_props",
            Metric::PropTris => "prop_tris",
            Metric::DynamicProps => "dynamic_props",
            Metric::DrawCalls => "draw_calls",
            Metric::TextureMb => "texture_mb",
            Metric::Lights => "lights",
            Metric::Particles => "particles",
        }
    }

    pub fn from_id(id: &str) -> Option<Metric> {
        Metric::ALL.into_iter().find(|m| m.id() == id)
    }

    pub fn index(self) -> usize {
        Metric::ALL.iter().position(|m| *m == self).unwrap_or(0)
    }

    /// SDK 2013 defaults (yellow from, red from). Rules of thumb for a DX9 Source 2013 singleplayer game on a
    /// mid-range PC; where each comes from is documented in docs/en/features/budget.md.
    pub fn default_thresholds(self) -> [f64; 2] {
        match self {
            Metric::WorldTris => [40_000.0, 80_000.0],
            Metric::StaticProps => [250.0, 500.0],
            Metric::PropTris => [150_000.0, 300_000.0],
            Metric::DynamicProps => [60.0, 120.0],
            Metric::DrawCalls => [1_500.0, 3_000.0],
            Metric::TextureMb => [256.0, 512.0],
            Metric::Lights => [8.0, 16.0],
            Metric::Particles => [8.0, 16.0],
        }
    }
}

/// How a value compares with its thresholds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Ok,
    Warn,
    Over,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds(pub [[f64; 2]; 8]);

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds(Metric::ALL.map(Metric::default_thresholds))
    }
}

impl Thresholds {
    pub fn get(&self, m: Metric) -> [f64; 2] {
        self.0[m.index()]
    }

    pub fn level(&self, m: Metric, v: f64) -> Level {
        let [warn, over] = self.get(m);
        if over > 0.0 && v >= over {
            Level::Over
        } else if warn > 0.0 && v >= warn {
            Level::Warn
        } else {
            Level::Ok
        }
    }

    /// Value divided by its red threshold (1.0 = at the red line).
    pub fn share(&self, m: Metric, v: f64) -> f64 {
        let over = self.get(m)[1];
        if over > 0.0 { v / over } else { 0.0 }
    }
}

/// What the mounted content says about one model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelFacts {
    /// Triangles of LOD 0 (first body part choice).
    pub triangles: u32,
    pub lods: u32,
    pub meshes: u32,
    /// Half the diagonal of its bounds.
    pub radius: f64,
    pub materials: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropKind {
    Static,
    Dynamic,
    Physics,
}

#[derive(Clone, Debug)]
struct Face {
    center: DVec3,
    normal: DVec3,
    dist: f64,
    radius: f64,
    tris: u32,
    material: u32,
    disp: bool,
    clusters: Box<[u32]>,
}

#[derive(Clone, Debug)]
struct Prop {
    obj: ObjRef,
    origin: DVec3,
    kind: PropKind,
    model: u32,
    fade_max: f64,
    clusters: Box<[u32]>,
}

#[derive(Clone, Debug)]
struct SceneModel {
    tris: u32,
    lods: u32,
    meshes: u32,
    radius: f64,
    materials: Vec<u32>,
    known: bool,
}

#[derive(Clone, Debug)]
struct Light {
    obj: ObjRef,
    origin: DVec3,
    range: f64,
    dynamic: bool,
    clusters: Box<[u32]>,
}

#[derive(Clone, Debug)]
struct Particle {
    obj: ObjRef,
    origin: DVec3,
    clusters: Box<[u32]>,
}

/// Where a view estimate looks from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewPoint {
    pub eye: DVec3,
    /// None: every direction (a sphere around the eye).
    pub forward: Option<DVec3>,
    pub fov_y_deg: f64,
    pub aspect: f64,
}

impl ViewPoint {
    pub fn looking(eye: DVec3, forward: DVec3, fov_y_deg: f64, aspect: f64) -> Self {
        ViewPoint { eye, forward: Some(forward.normalize_or(DVec3::X)), fov_y_deg, aspect }
    }

    /// Half-angle (radians) of the cone that holds the view frustum (through its corners).
    fn half_angle(&self) -> f64 {
        let ty = (self.fov_y_deg.clamp(1.0, 179.0).to_radians() * 0.5).tan();
        let tx = ty * self.aspect.clamp(0.1, 10.0);
        (tx * tx + ty * ty).sqrt().atan()
    }
}

/// How visibility was decided for an estimate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VisSource {
    /// The compiled BSP's PVS, then the view cone and distance.
    Pvs,
    /// The view cone and distance only (no compiled visibility, or the eye is outside the world).
    #[default]
    Frustum,
}

impl VisSource {
    pub fn id(self) -> &'static str {
        match self {
            VisSource::Pvs => "pvs",
            VisSource::Frustum => "frustum",
        }
    }
}

/// The estimate for one view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewCost {
    pub world_faces: u32,
    pub world_tris: u32,
    pub displacements: u32,
    /// Triangles of the visible displacements (part of world_tris).
    pub displacement_tris: u32,
    pub static_props: u32,
    pub static_prop_tris: u32,
    pub dynamic_props: u32,
    pub physics_props: u32,
    pub dynamic_prop_tris: u32,
    pub draw_calls: u32,
    pub world_materials: u32,
    pub texture_bytes: u64,
    pub switchable_lights: u32,
    pub dynamic_lights: u32,
    pub particles: u32,
    /// Props whose model the content did not describe (counted with 0 triangles).
    pub unknown_models: u32,
    pub source: VisSource,
    /// The visible props with the most triangles.
    pub top_props: Vec<(ObjRef, u32)>,
    /// The visible lights and particle systems.
    pub lights_seen: Vec<ObjRef>,
    pub particles_seen: Vec<ObjRef>,
}

impl ViewCost {
    pub fn value(&self, m: Metric) -> f64 {
        match m {
            Metric::WorldTris => f64::from(self.world_tris),
            Metric::StaticProps => f64::from(self.static_props),
            Metric::PropTris => f64::from(self.static_prop_tris) + f64::from(self.dynamic_prop_tris),
            Metric::DynamicProps => f64::from(self.dynamic_props) + f64::from(self.physics_props),
            Metric::DrawCalls => f64::from(self.draw_calls),
            Metric::TextureMb => self.texture_bytes as f64 / (1024.0 * 1024.0),
            Metric::Lights => f64::from(self.switchable_lights) + f64::from(self.dynamic_lights),
            Metric::Particles => f64::from(self.particles),
        }
    }

    /// The worst metric and its share of its red threshold.
    pub fn worst(&self, t: &Thresholds) -> (Metric, f64) {
        Metric::ALL
            .into_iter()
            .map(|m| (m, t.share(m, self.value(m))))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((Metric::WorldTris, 0.0))
    }
}

/// What a scene is built from.
pub struct SceneInput<'a> {
    pub snap: &'a MapSnapshot,
    /// Model facts by lower-case model path.
    pub models: &'a HashMap<String, ModelFacts>,
    /// Texture bytes (with mipmaps) by lower-case material name.
    pub texture_bytes: &'a HashMap<String, u64>,
    pub vis: Option<Arc<BspVis>>,
}

/// The map as the view estimate sees it.
#[derive(Clone, Debug, Default)]
pub struct ViewScene {
    faces: Vec<Face>,
    props: Vec<Prop>,
    models: Vec<SceneModel>,
    lights: Vec<Light>,
    particles: Vec<Particle>,
    materials: Vec<u64>,
    material_names: Vec<String>,
    vis: Option<Arc<BspVis>>,
    /// The far plane: farz of an env_fog_controller, when one sets it.
    pub farz: Option<f64>,
    pub serial: u64,
    pub bounds: [DVec3; 2],
}

/// Distance within which a particle system counts as "in range".
pub const PARTICLE_RANGE: f64 = 2048.0;
/// Radius given to a particle system for the view cone test.
const PARTICLE_RADIUS: f64 = 128.0;
/// Range of a switchable light without a distance key.
const LIGHT_RANGE: f64 = 512.0;
/// Eye height above a floor for the heatmap samples (standing player eye in HL2: 64).
pub const EYE_HEIGHT: f64 = 64.0;

fn is_tool(material: &str) -> bool {
    let m = material.trim_start_matches(['/', '\\']).to_ascii_lowercase();
    m.starts_with("tools/") || m.starts_with("tools\\")
}

fn num(e: &hp_vmf::Entity, key: &str) -> Option<f64> {
    e.get(key).and_then(|v| v.split_whitespace().next()?.parse::<f64>().ok()).filter(|v| v.is_finite())
}

fn prop_kind(class: &str) -> Option<PropKind> {
    let c = class.to_ascii_lowercase();
    if c == "prop_static" {
        Some(PropKind::Static)
    } else if c.starts_with("prop_physics") || c == "physics_prop" || c == "prop_sphere" {
        Some(PropKind::Physics)
    } else if c == "prop_detail" || c == "env_sprite" || c.starts_with("func_") || c.starts_with("info_") {
        None
    } else {
        Some(PropKind::Dynamic)
    }
}

/// LOD a model shows at this distance: Source switches by screen size; this uses one LOD step per doubling of
/// distance beyond 8 radii (about where the HL2 props' $lod thresholds fall at 75 degrees FOV). Each LOD is
/// taken as half the triangles of the one before.
pub fn lod_for(radius: f64, dist: f64, lods: u32) -> u32 {
    if lods <= 1 {
        return 0;
    }
    let near = (radius.max(4.0)) * 8.0;
    if dist <= near {
        return 0;
    }
    let steps = (dist / near).log2().floor() as u32 + 1;
    steps.min(lods - 1)
}

/// VBSP splits brush faces on the BSP tree and adds vertices to fix T-junctions, so a compiled face has more
/// triangles than the editor polygon: about 1.5 times as many on the Black Stasis 2 maps measured against their
/// compiled BSPs (power station: 3.2 triangles per compiled face against 2.1 per editor face).
pub const BRUSH_TRI_FACTOR: f64 = 1.5;

fn brush_tris(vertices: usize) -> u32 {
    ((vertices.saturating_sub(2)) as f64 * BRUSH_TRI_FACTOR).round() as u32
}

fn lod_tris(tris: u32, lod: u32) -> u32 {
    (tris >> lod.min(16)).max(tris.min(1))
}

/// Base texture bytes of a material with its mipmaps: DXT5 (1 byte per pixel) when it has alpha, else DXT1.
pub fn texture_bytes(width: u32, height: u32, alpha: bool) -> u64 {
    let px = u64::from(width.max(4)) * u64::from(height.max(4));
    let base = if alpha { px } else { px / 2 };
    base * 4 / 3
}

impl ViewScene {
    pub fn build(input: &SceneInput<'_>, cancel: &AtomicBool) -> Option<ViewScene> {
        let snap = input.snap;
        let vis = input.vis.clone().filter(|v| v.has_visibility());
        let clusters_of = |min: DVec3, max: DVec3| -> Box<[u32]> {
            match &vis {
                Some(v) => v.clusters_in_box(min, max).into_boxed_slice(),
                None => Box::default(),
            }
        };
        let mut material_index: HashMap<String, u32> = HashMap::new();
        let mut materials: Vec<u64> = Vec::new();
        let mut material_names: Vec<String> = Vec::new();
        let mut mat = |name: &str| -> u32 {
            let key = name.to_ascii_lowercase().replace('\\', "/");
            if let Some(i) = material_index.get(&key) {
                return *i;
            }
            let i = materials.len() as u32;
            materials.push(input.texture_bytes.get(&key).copied().unwrap_or(0));
            material_names.push(key.clone());
            material_index.insert(key, i);
            i
        };
        let mut bmin = DVec3::splat(f64::INFINITY);
        let mut bmax = DVec3::splat(f64::NEG_INFINITY);
        let mut faces = Vec::new();
        for (n, s) in snap.solids.iter().enumerate() {
            if n % 512 == 0 && cancel.load(Ordering::Relaxed) {
                return None;
            }
            if !snap.is_visible(ObjRef::Solid(s.id)) {
                continue;
            }
            for f in &s.geom.faces {
                let Some(side) = s.sides.get(f.side_index) else { continue };
                let name = snap.material_key(side.material);
                if is_tool(name) || f.vertices.len() < 3 {
                    continue;
                }
                let tris = if side.disp && (2..=4).contains(&side.disp_power) {
                    let n = 1u32 << side.disp_power;
                    2 * n * n
                } else {
                    brush_tris(f.vertices.len())
                };
                let center = f.center();
                let radius = f.vertices.iter().map(|v| (*v - center).length()).fold(0.0, f64::max);
                let (mut fmin, mut fmax) = (center, center);
                for v in &f.vertices {
                    fmin = fmin.min(*v);
                    fmax = fmax.max(*v);
                }
                bmin = bmin.min(fmin);
                bmax = bmax.max(fmax);
                let normal = f.normal();
                let pad = normal * 1.0 + DVec3::splat(0.5);
                faces.push(Face {
                    center,
                    normal,
                    dist: normal.dot(center),
                    radius,
                    tris,
                    material: mat(name),
                    disp: side.disp,
                    clusters: clusters_of(fmin.min(fmin + pad), fmax.max(fmax + pad)),
                });
            }
        }
        let mut model_index: HashMap<String, u32> = HashMap::new();
        let mut models: Vec<SceneModel> = Vec::new();
        let (mut props, mut lights, mut particles) = (Vec::new(), Vec::new(), Vec::new());
        let mut farz = None;
        for (n, r) in snap.entities.iter().enumerate() {
            if n % 512 == 0 && cancel.load(Ordering::Relaxed) {
                return None;
            }
            let e = &r.entity;
            let obj = ObjRef::Entity(e.id);
            if !snap.is_visible(obj) {
                continue;
            }
            let class = e.classname.to_ascii_lowercase();
            let origin = e.origin().unwrap_or(DVec3::ZERO);
            match class.as_str() {
                "env_fog_controller" => {
                    if let Some(z) = num(e, "farz").filter(|z| *z > 0.0) {
                        farz = Some(farz.map_or(z, |f: f64| f.max(z)));
                    }
                    continue;
                }
                "light" | "light_spot" => {
                    if e.get("targetname").is_some_and(|t| !t.trim().is_empty()) {
                        let range = num(e, "_zero_percent_distance")
                            .filter(|d| *d > 0.0)
                            .or_else(|| num(e, "_fifty_percent_distance").filter(|d| *d > 0.0).map(|d| d * 2.0))
                            .or_else(|| num(e, "_distance").filter(|d| *d > 0.0))
                            .unwrap_or(LIGHT_RANGE);
                        let c = clusters_of(origin - DVec3::splat(8.0), origin + DVec3::splat(8.0));
                        lights.push(Light { obj, origin, range, dynamic: false, clusters: c });
                    }
                    continue;
                }
                "light_dynamic" | "env_projectedtexture" => {
                    let key = if class == "light_dynamic" { "distance" } else { "farz" };
                    let fallback = if class == "light_dynamic" { 120.0 } else { 750.0 };
                    let range = num(e, key).filter(|d| *d > 0.0).unwrap_or(fallback);
                    let c = clusters_of(origin - DVec3::splat(8.0), origin + DVec3::splat(8.0));
                    lights.push(Light { obj, origin, range, dynamic: true, clusters: c });
                    continue;
                }
                "info_particle_system" => {
                    let c = clusters_of(origin - DVec3::splat(16.0), origin + DVec3::splat(16.0));
                    particles.push(Particle { obj, origin, clusters: c });
                    continue;
                }
                _ => {}
            }
            let Some(model) = e.get("model").map(str::trim).filter(|m| m.to_ascii_lowercase().ends_with(".mdl")) else {
                continue;
            };
            let Some(kind) = prop_kind(&class) else { continue };
            let key = model.to_ascii_lowercase().replace('\\', "/");
            let m = match model_index.get(&key) {
                Some(i) => *i,
                None => {
                    let i = models.len() as u32;
                    let facts = input.models.get(&key);
                    models.push(match facts {
                        Some(f) => SceneModel {
                            tris: f.triangles,
                            lods: f.lods.max(1),
                            meshes: f.meshes.max(1),
                            radius: if f.radius > 0.0 { f.radius } else { 32.0 },
                            materials: f.materials.iter().map(|n| mat(n)).collect(),
                            known: true,
                        },
                        None => {
                            SceneModel { tris: 0, lods: 1, meshes: 1, radius: 32.0, materials: Vec::new(), known: false }
                        }
                    });
                    model_index.insert(key, i);
                    i
                }
            };
            let radius = models[m as usize].radius;
            let fade_max = num(e, "fademaxdist").filter(|d| *d > 0.0).unwrap_or(0.0);
            let r = radius.min(256.0);
            let c = clusters_of(origin - DVec3::splat(r), origin + DVec3::splat(r));
            props.push(Prop { obj, origin, kind, model: m, fade_max, clusters: c });
        }
        if !bmin.is_finite() {
            bmin = DVec3::ZERO;
            bmax = DVec3::ZERO;
        }
        Some(ViewScene {
            faces,
            props,
            models,
            lights,
            particles,
            materials,
            material_names,
            vis,
            farz,
            serial: snap.content_serial,
            bounds: [bmin, bmax],
        })
    }

    pub fn has_vis(&self) -> bool {
        self.vis.is_some()
    }

    pub fn face_count(&self) -> usize {
        self.faces.len()
    }

    pub fn prop_count(&self) -> usize {
        self.props.len()
    }

    /// Models of the scene the content did not describe.
    pub fn unknown_models(&self) -> usize {
        self.models.iter().filter(|m| !m.known).count()
    }

    /// Unique material names the scene uses (world and props), with their texture bytes.
    pub fn materials(&self) -> impl Iterator<Item = (&str, u64)> {
        self.material_names.iter().map(String::as_str).zip(self.materials.iter().copied())
    }

    fn pvs_at(&self, eye: DVec3) -> Option<Vec<bool>> {
        let vis = self.vis.as_ref()?;
        vis.visible_from(vis.cluster_at(eye)?)
    }

    /// Estimate what the engine draws from this view point.
    pub fn cost(&self, v: &ViewPoint) -> ViewCost {
        let pvs = self.pvs_at(v.eye);
        self.cost_with(v, pvs.as_deref())
    }

    fn cost_with(&self, v: &ViewPoint, pvs: Option<&[bool]>) -> ViewCost {
        let source = if pvs.is_some() { VisSource::Pvs } else { VisSource::Frustum };
        let mut out = ViewCost { source, ..ViewCost::default() };
        let far = self.farz.unwrap_or(f64::INFINITY);
        let half = v.half_angle();
        let cos_half = half.cos();
        let in_pvs = |c: &[u32]| match pvs {
            None => true,
            Some(p) => c.is_empty() || c.iter().any(|c| p.get(*c as usize).copied().unwrap_or(true)),
        };
        let in_view = |center: DVec3, radius: f64, range: f64| -> bool {
            let d = center - v.eye;
            let dist = d.length();
            if dist - radius > range {
                return false;
            }
            if dist <= radius {
                return true;
            }
            let Some(f) = v.forward else { return true };
            let cos = d.dot(f) / dist;
            if cos >= cos_half {
                return true;
            }
            // The sphere reaches into the cone: angle to the axis minus the sphere's angular radius.
            let ang = cos.clamp(-1.0, 1.0).acos() - (radius / dist).clamp(0.0, 1.0).asin();
            ang <= half
        };
        let mut used = vec![false; self.materials.len()];
        let mut mark = |m: u32, out: &mut ViewCost, world: bool| {
            if let Some(u) = used.get_mut(m as usize)
                && !*u
            {
                *u = true;
                out.texture_bytes += self.materials[m as usize];
                if world {
                    out.world_materials += 1;
                }
            }
        };
        for f in &self.faces {
            if !f.disp && f.normal.dot(v.eye) - f.dist < 0.0 {
                continue;
            }
            if !in_view(f.center, f.radius, far) || !in_pvs(&f.clusters) {
                continue;
            }
            out.world_faces += 1;
            out.world_tris = out.world_tris.saturating_add(f.tris);
            out.displacements += u32::from(f.disp);
            if f.disp {
                out.displacement_tris = out.displacement_tris.saturating_add(f.tris);
            }
            mark(f.material, &mut out, true);
        }
        let mut prop_calls = 0u32;
        let mut top: Vec<(ObjRef, u32)> = Vec::new();
        for p in &self.props {
            let m = &self.models[p.model as usize];
            let range = if p.fade_max > 0.0 { p.fade_max.min(far) } else { far };
            if !in_view(p.origin, m.radius, range) || !in_pvs(&p.clusters) {
                continue;
            }
            let dist = (p.origin - v.eye).length();
            let tris = lod_tris(m.tris, lod_for(m.radius, dist, m.lods));
            match p.kind {
                PropKind::Static => {
                    out.static_props += 1;
                    out.static_prop_tris = out.static_prop_tris.saturating_add(tris);
                }
                PropKind::Dynamic => {
                    out.dynamic_props += 1;
                    out.dynamic_prop_tris = out.dynamic_prop_tris.saturating_add(tris);
                }
                PropKind::Physics => {
                    out.physics_props += 1;
                    out.dynamic_prop_tris = out.dynamic_prop_tris.saturating_add(tris);
                }
            }
            out.unknown_models += u32::from(!m.known);
            prop_calls = prop_calls.saturating_add(m.meshes.max(1));
            for &mt in &m.materials {
                mark(mt, &mut out, false);
            }
            top.push((p.obj, tris));
        }
        top.sort_by_key(|t| std::cmp::Reverse(t.1));
        top.truncate(8);
        out.top_props = top;
        out.draw_calls = out.world_materials.saturating_add(prop_calls);
        for l in &self.lights {
            if in_view(l.origin, l.range, far.max(l.range)) && in_pvs(&l.clusters) {
                if l.dynamic {
                    out.dynamic_lights += 1;
                } else {
                    out.switchable_lights += 1;
                }
                out.lights_seen.push(l.obj);
            }
        }
        for p in &self.particles {
            if in_view(p.origin, PARTICLE_RADIUS, PARTICLE_RANGE.min(far)) && in_pvs(&p.clusters) {
                out.particles += 1;
                out.particles_seen.push(p.obj);
            }
        }
        out
    }

    /// Eye positions to sample: one per grid cell (and floor height band of 128 units) that holds an upward
    /// facing world face (a floor), at standing eye height above it.
    pub fn sample_points(&self, cell: f64, max: usize) -> (f64, Vec<DVec3>) {
        let mut cell = cell.max(64.0);
        loop {
            let mut seen: HashMap<(i64, i64, i64), DVec3> = HashMap::new();
            for f in self.faces.iter().filter(|f| f.normal.z >= 0.7) {
                let k = (
                    (f.center.x / cell).floor() as i64,
                    (f.center.y / cell).floor() as i64,
                    (f.center.z / 128.0).floor() as i64,
                );
                seen.entry(k).or_insert_with(|| {
                    DVec3::new((k.0 as f64 + 0.5) * cell, (k.1 as f64 + 0.5) * cell, f.center.z + EYE_HEIGHT)
                });
            }
            if seen.len() <= max.max(1) || cell > 1.0e5 {
                let mut pts: Vec<DVec3> = seen.into_values().collect();
                pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)).then(a.z.total_cmp(&b.z)));
                pts.truncate(max.max(1));
                return (cell, pts);
            }
            cell *= 1.5;
        }
    }

    /// The heatmap: at each sample, the worst of four views (north, east, south, west, 75 degrees FOV, 4:3).
    /// Returns None when cancelled.
    pub fn heatmap(&self, t: &Thresholds, cell: f64, max: usize, cancel: &AtomicBool) -> Option<Heatmap> {
        let (cell, pts) = self.sample_points(cell, max);
        let mut cells = Vec::with_capacity(pts.len());
        for eye in pts {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let pvs = self.pvs_at(eye);
            let mut best: Option<(f64, ViewCost, f64)> = None;
            for yaw in [0.0f64, 90.0, 180.0, 270.0] {
                let (s, c) = yaw.to_radians().sin_cos();
                let v = ViewPoint::looking(eye, DVec3::new(c, s, 0.0), 75.0, 4.0 / 3.0);
                let cost = self.cost_with(&v, pvs.as_deref());
                let score = cost.worst(t).1;
                if best.as_ref().is_none_or(|b| score > b.0) {
                    best = Some((score, cost, yaw));
                }
            }
            if let Some((score, cost, yaw)) = best {
                let (worst, _) = cost.worst(t);
                cells.push(HeatCell { eye, yaw, score, worst, values: Metric::ALL.map(|m| cost.value(m)) });
            }
        }
        Some(Heatmap { cell, cells })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HeatCell {
    pub eye: DVec3,
    /// Yaw (degrees) of the worst of the four views.
    pub yaw: f64,
    /// Worst metric's share of its red threshold.
    pub score: f64,
    pub worst: Metric,
    /// Every metric of the worst view, in [`Metric::ALL`] order.
    pub values: [f64; 8],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heatmap {
    pub cell: f64,
    pub cells: Vec<HeatCell>,
}

impl Heatmap {
    /// The worst cells first.
    pub fn worst(&self, n: usize) -> Vec<&HeatCell> {
        let mut v: Vec<&HeatCell> = self.cells.iter().collect();
        v.sort_by(|a, b| b.score.total_cmp(&a.score));
        v.truncate(n);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;
    use crate::scene::Owner;
    use crate::tests::box_sides;

    fn pe(doc: &mut Document, class: &str, o: DVec3, kv: &[(&str, &str)]) -> crate::EditResult<hp_vmf::Id> {
        let kv: Vec<(String, String)> = kv.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        doc.create_point_entity(class, o, &kv)
    }

    fn scene(doc: &Document, models: &HashMap<String, ModelFacts>) -> ViewScene {
        let snap = MapSnapshot::capture(doc);
        let tex: HashMap<String, u64> = [("brick/wall".to_owned(), 1000u64)].into_iter().collect();
        let input = SceneInput { snap: &snap, models, texture_bytes: &tex, vis: None };
        ViewScene::build(&input, &AtomicBool::new(false)).expect("scene")
    }

    #[test]
    fn faces_behind_the_eye_or_facing_away_are_not_counted() {
        let mut doc = Document::new_empty();
        let (a, b) = (DVec3::new(256.0, -64.0, -64.0), DVec3::new(384.0, 64.0, 64.0));
        doc.create_solid(box_sides(a, b, "BRICK/WALL"), Owner::World).expect("solid");
        doc.create_solid(box_sides(DVec3::splat(-2000.0), DVec3::splat(-1900.0), "TOOLS/TOOLSNODRAW"), Owner::World)
            .expect("nodraw");
        let s = scene(&doc, &HashMap::new());
        assert_eq!(s.face_count(), 6, "tool faces are left out");
        let look = s.cost(&ViewPoint::looking(DVec3::ZERO, DVec3::X, 75.0, 4.0 / 3.0));
        assert_eq!(look.world_faces, 1, "only the face toward the eye");
        assert_eq!(look.world_tris, 3, "2 editor triangles times the VBSP factor");
        assert_eq!(look.draw_calls, 1);
        assert!(look.texture_bytes > 0);
        assert_eq!(look.source, VisSource::Frustum);
        let away = s.cost(&ViewPoint::looking(DVec3::ZERO, DVec3::NEG_X, 75.0, 4.0 / 3.0));
        assert_eq!(away.world_faces, 0);
        let all = s.cost(&ViewPoint { eye: DVec3::ZERO, forward: None, fov_y_deg: 75.0, aspect: 1.0 });
        assert_eq!(all.world_faces, 1);
    }

    #[test]
    fn props_lods_fade_and_kinds() {
        let mut doc = Document::new_empty();
        let mdl = ("model", "models/a.mdl");
        pe(&mut doc, "prop_static", DVec3::new(200.0, 0.0, 0.0), &[mdl]).expect("a");
        pe(&mut doc, "prop_static", DVec3::new(4000.0, 0.0, 0.0), &[mdl]).expect("far");
        pe(&mut doc, "prop_static", DVec3::new(300.0, 0.0, 0.0), &[mdl, ("fademaxdist", "100")]).expect("faded");
        pe(&mut doc, "prop_physics", DVec3::new(300.0, 10.0, 0.0), &[("model", "models/b.mdl")]).expect("phys");
        pe(&mut doc, "prop_dynamic", DVec3::new(300.0, -10.0, 0.0), &[mdl]).expect("dyn");
        pe(&mut doc, "light", DVec3::new(100.0, 0.0, 0.0), &[("targetname", "sw")]).expect("light");
        pe(&mut doc, "light", DVec3::new(100.0, 0.0, 0.0), &[]).expect("static light");
        pe(&mut doc, "info_particle_system", DVec3::new(500.0, 0.0, 0.0), &[]).expect("fx");
        let facts = ModelFacts { triangles: 1000, lods: 4, meshes: 2, radius: 16.0, materials: vec!["brick/wall".into()] };
        let models: HashMap<String, ModelFacts> = [("models/a.mdl".to_owned(), facts)].into_iter().collect();
        let s = scene(&doc, &models);
        let c = s.cost(&ViewPoint::looking(DVec3::ZERO, DVec3::X, 75.0, 4.0 / 3.0));
        assert_eq!(c.static_props, 2, "the faded prop is out");
        assert_eq!(c.static_prop_tris, (1000 >> 1) + (1000 >> 3), "LOD 1 at 200 units, the far prop at its last LOD");
        assert_eq!(c.physics_props, 1);
        assert_eq!(c.dynamic_props, 1);
        assert_eq!(c.unknown_models, 1);
        assert_eq!(c.switchable_lights, 1, "unnamed lights are baked");
        assert_eq!(c.particles, 1);
        assert_eq!(c.draw_calls, 2 + 2 + 1 + 2);
        assert_eq!(c.texture_bytes, 1000);
        assert_eq!(c.top_props.first().map(|t| t.1), Some(500), "LOD 1 at 200-300 units");
    }

    #[test]
    fn lods_thresholds_and_heatmap() {
        assert_eq!(lod_for(16.0, 100.0, 4), 0);
        assert_eq!(lod_for(16.0, 200.0, 4), 1);
        assert_eq!(lod_for(16.0, 600.0, 4), 3);
        assert_eq!(lod_for(16.0, 1.0e6, 1), 0);
        let t = Thresholds::default();
        assert_eq!(t.level(Metric::DrawCalls, 10.0), Level::Ok);
        assert_eq!(t.level(Metric::DrawCalls, 1600.0), Level::Warn);
        assert_eq!(t.level(Metric::DrawCalls, 3000.0), Level::Over);
        for m in Metric::ALL {
            assert_eq!(Metric::from_id(m.id()), Some(m));
            let [w, o] = m.default_thresholds();
            assert!(w < o);
        }
        assert_eq!(texture_bytes(512, 512, false), 512 * 512 / 2 * 4 / 3);
        let mut doc = Document::new_empty();
        for i in 0..4 {
            let o = DVec3::new(f64::from(i) * 512.0, 0.0, -16.0);
            doc.create_solid(box_sides(o, o + DVec3::new(512.0, 512.0, 16.0), "BRICK/WALL"), Owner::World).expect("floor");
        }
        let s = scene(&doc, &HashMap::new());
        let h = s.heatmap(&t, 512.0, 100, &AtomicBool::new(false)).expect("heat");
        assert_eq!(h.cells.len(), 4);
        assert!(h.cells.iter().all(|c| (c.eye.z - EYE_HEIGHT).abs() < 1e-6));
        assert!(s.heatmap(&t, 512.0, 100, &AtomicBool::new(true)).is_none());
        let (cell, pts) = s.sample_points(64.0, 2);
        assert!(pts.len() <= 2 && cell > 64.0);
    }
}
