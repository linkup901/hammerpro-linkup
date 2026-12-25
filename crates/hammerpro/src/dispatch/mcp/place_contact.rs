//! CSEET Precision Placement: collects the moving object and the surfaces around it from the
//! map into a [`ContactScene`], the one source of every contact measurement.

use std::sync::Arc;

use glam::DVec3;
use hp_app::AppState;
use hp_editor::ObjRef;
use hp_geom::Aabb;
use hp_shape::TriMesh;
use hp_shape::contact::{
    ContactLevels, ContactScene, MovingShape, Piece, Receiver, ReceiverId, ReceiverKind, ShapeMode,
};

use super::place_scan;
use super::place_world::{self as pw, Key, Obj};
use super::tools_place as tp;

/// How a scene is collected.
#[derive(Clone, Debug)]
pub(crate) struct ContactOptions {
    /// Surfaces farther than this are not reported by `probe`.
    pub(crate) reach: f64,
    /// How far the object may move before a new scene is needed (see `ContactScene::covers`).
    pub(crate) travel: f64,
    /// An extra box to collect receivers in, for long casts (world space).
    pub(crate) also: Option<Aabb>,
    pub(crate) mode: ShapeMode,
    /// The user's contact points of the moving objects, in world space (custom points mode).
    pub(crate) points: Vec<DVec3>,
    pub(crate) levels: ContactLevels,
}

impl Default for ContactOptions {
    fn default() -> Self {
        Self {
            reach: 64.0,
            travel: 256.0,
            also: None,
            mode: ShapeMode::Auto,
            points: Vec::new(),
            levels: ContactLevels::default(),
        }
    }
}

pub(super) fn sky_material(material: &str) -> bool {
    let m = material.trim().replace('\\', "/").to_ascii_lowercase();
    m.starts_with("tools/toolsskybox")
}

/// The rooms of the 3D skyboxes, seen from each `sky_camera` in the six directions. A camera
/// that is not closed in gives no room.
pub(super) fn sky_boxes(state: &AppState) -> Vec<Aabb> {
    let scene = state.doc.scene();
    place_scan::sky_cameras(state)
        .into_iter()
        .filter_map(|c| {
            let (mut lo, mut hi) = (c, c);
            for d in [DVec3::X, DVec3::NEG_X, DVec3::Y, DVec3::NEG_Y, DVec3::Z, DVec3::NEG_Z] {
                let ray = hp_geom::Ray::new(c, d);
                let t = scene
                    .solids()
                    .values()
                    .filter(|n| n.owner == hp_editor::Owner::World && !n.bounds.contains_point(c))
                    .filter(|n| n.bounds.ray_intersect(&ray).is_some())
                    .filter_map(|n| hp_geom::ray_solid(&ray, &n.geom).map(|h| h.0))
                    .fold(f64::INFINITY, f64::min);
                if !t.is_finite() {
                    return None;
                }
                lo = lo.min(c + d * t);
                hi = hi.max(c + d * t);
            }
            Some(Aabb::new(lo, hi).expand(1.0))
        })
        .collect()
}

/// True when all corners are behind all faces, so the mesh is one convex brush.
fn convex(m: &TriMesh) -> bool {
    let mut planes: Vec<(DVec3, f64)> = Vec::new();
    for (i, n) in m.normals.iter().enumerate() {
        let d = n.dot(m.verts[m.tris[i][0] as usize]);
        if !planes.iter().any(|(k, e)| k.dot(*n) > 1.0 - 1e-6 && (e - d).abs() < 0.01) {
            planes.push((*n, d));
        }
        if planes.len() > 128 {
            return false;
        }
    }
    planes.len() >= 4 && planes.iter().all(|(n, d)| m.verts.iter().all(|v| v.dot(*n) <= d + 0.05))
}

fn model_pieces(state: &AppState, obj: &Obj, mode: ShapeMode) -> Vec<Piece> {
    obj.models
        .iter()
        .map(|m| {
            let key = hp_shape::shape_key(&m.path, m.pose.as_deref());
            match pw::model_shape(state.assets.fs(), &key, m.body) {
                Ok(shape) if mode == ShapeMode::BoundingBox => {
                    let b = shape.render.transformed(&m.matrix).bounds();
                    Piece::Mesh(Arc::new(TriMesh::convex_box(b.min, b.max, 0)))
                }
                Ok(shape) => Piece::Model { shape, matrix: m.matrix, collision: mode == ShapeMode::Collision },
                Err(_) => {
                    let o = m.matrix.transform_point3(DVec3::ZERO);
                    let b = m.fallback.unwrap_or_else(|| Aabb::new(o, o).expand(8.0));
                    Piece::Mesh(Arc::new(TriMesh::convex_box(b.min, b.max, 0)))
                }
            }
        })
        .collect()
}

/// The render meshes of an object's models, without the ones that could not be loaded.
pub(super) fn exact_models(state: &AppState, obj: &Obj) -> Vec<Piece> {
    model_pieces(state, obj, ShapeMode::Auto).into_iter().filter(|p| matches!(p, Piece::Model { .. })).collect()
}

fn id_of(o: &Obj) -> ReceiverId {
    match o.key {
        Key::Solid(i) => ReceiverId::Solid(i),
        Key::Entity(i) | Key::Group(i) => ReceiverId::Entity(i),
    }
}

/// The receiving surfaces of one object of the map.
fn receivers_of(state: &AppState, o: Obj, mode: ShapeMode, out: &mut Vec<Receiver>) {
    let id = id_of(&o);
    let label = place_scan::label(&o);
    let wants = |k: ReceiverKind| match mode {
        ShapeMode::BrushFaces => k == ReceiverKind::Brush,
        ShapeMode::Displacement => k == ReceiverKind::Displacement,
        ShapeMode::RenderMesh => k == ReceiverKind::Model,
        _ => true,
    };
    if wants(ReceiverKind::Model) {
        for p in model_pieces(state, &o, mode) {
            // A box is a closed convex shape: measured like a brush, named like a model.
            out.push(Receiver::new(id, ReceiverKind::Model, label.clone(), p));
        }
    }
    let disp = o.kind == "displacement";
    for m in o.meshes {
        let kind = if m.closed || (!disp && convex(&m)) { ReceiverKind::Brush } else { ReceiverKind::Displacement };
        if wants(kind) {
            out.push(Receiver::new(id, kind, label.clone(), Piece::Mesh(Arc::new(m))));
        }
    }
}

/// The shape of the objects being placed, or `None` when they have none.
pub(crate) fn moving_shape(state: &AppState, objs: &[ObjRef], opts: &ContactOptions) -> Option<MovingShape> {
    if opts.mode == ShapeMode::CustomPoints && !opts.points.is_empty() {
        return Some(MovingShape::from_points(&opts.points));
    }
    let mut pieces: Vec<Piece> = Vec::new();
    for r in objs {
        let Some(o) = pw::obj_for(state, *r, false) else { continue };
        pieces.extend(model_pieces(state, &o, opts.mode));
        pieces.extend(o.meshes.into_iter().map(|m| Piece::Mesh(Arc::new(m))));
    }
    let shape = MovingShape::new(&pieces);
    if shape.is_empty() {
        return None;
    }
    if opts.mode == ShapeMode::BoundingBox {
        let b = shape.bounds();
        return Some(MovingShape::from_mesh(TriMesh::convex_box(b.min, b.max, 0)));
    }
    Some(shape)
}

/// Collects the scene of a drag or of a command. Tool textures, triggers, hidden objects, sky
/// brushes and (from outside it) the 3D skybox room are never receivers.
pub(crate) fn contact_scene(state: &AppState, objs: &[ObjRef], opts: &ContactOptions) -> Option<ContactScene> {
    let moving = moving_shape(state, objs, opts)?;
    let region = moving.bounds().expand(opts.reach + opts.travel.max(0.0));
    let wide = opts.also.map_or(region, |b| b.union(&region));
    let mut env = tp::env_for(state, objs, Some(wide), false, &[]);
    place_scan::drop_helpers(state, &mut env);
    let rooms = sky_boxes(state);
    let mid = moving.bounds().center();
    let inside = |p: DVec3| rooms.iter().any(|r| r.contains_point(p));
    let mover_in_sky = inside(mid);
    let doc = &state.doc;
    let scene = doc.scene();
    let mut receivers = Vec::new();
    for mut o in env {
        let visible = match o.key {
            Key::Solid(i) => doc.is_visible(ObjRef::Solid(i)),
            Key::Entity(i) | Key::Group(i) => doc.is_visible(ObjRef::Entity(i)),
        };
        if !visible || (!mover_in_sky && !rooms.is_empty() && inside(o.hint.center())) {
            continue;
        }
        let sky = |id: u32| scene.solid(id).is_some_and(|n| n.solid.sides.iter().any(|s| sky_material(&s.material)));
        if o.solid_ids.iter().any(|s| sky(*s)) {
            if o.solid_ids.len() == 1 {
                continue;
            }
            o.meshes.retain(|_| false);
        }
        receivers_of(state, o, opts.mode, &mut receivers);
    }
    Some(ContactScene::new(moving, receivers, wide, opts.reach, opts.levels))
}

/// The model of a prop and the matrix from its own space to the world.
pub(crate) fn point_model(state: &AppState, id: u32) -> Option<(String, glam::DMat4)> {
    let o = pw::entity_obj(state, id, false)?;
    let m = o.models.first().filter(|_| o.models.len() == 1)?;
    Some((m.path.clone(), m.matrix))
}

/// The user's contact points of these objects, in world space. Each object keeps its own, so
/// one-by-one commands must ask for one object at a time.
pub(crate) fn custom_points(state: &AppState, objs: &[ObjRef]) -> Vec<DVec3> {
    let all: hp_app::runtime::ContactPoints = state.sidecar.get();
    if all.models.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for r in objs {
        let ObjRef::Entity(id) = *r else { continue };
        let Some((model, m)) = point_model(state, id) else { continue };
        out.extend(all.models.get(&model).into_iter().flatten().map(|p| m.transform_point3(DVec3::from_array(*p))));
    }
    out
}

/// Sets (or with an empty list removes) the contact points of a model, in its own space.
pub(crate) fn set_points(state: &mut AppState, model: &str, points: Vec<[f64; 3]>) {
    let mut all: hp_app::runtime::ContactPoints = state.sidecar.get();
    let round = |p: [f64; 3]| p.map(|v| (v * 1e4).round() / 1e4);
    if points.is_empty() {
        all.models.remove(model);
    } else {
        all.models.insert(model.to_owned(), points.into_iter().map(round).collect());
    }
    state.sidecar.set(&all);
}
