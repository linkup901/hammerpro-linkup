//! Collision and bodies made from map objects.

use std::sync::Arc;

use glam::{DMat4, DVec3};
use hp_geom::{DispMesh, SolidGeom};
use hp_physics::{Body, ConvexPart, Simulation, Transform};
use hp_vmf::Entity;

pub fn append_mesh(
    vertices: &mut Vec<DVec3>,
    triangles: &mut Vec<[u32; 3]>,
    points: &[DVec3],
    faces: impl Iterator<Item = [u32; 3]>,
) {
    let first = vertices.len() as u32;
    vertices.extend_from_slice(points);
    triangles.extend(faces.map(|t| t.map(|i| first + i)));
}

/// The collision surface of a brush: its faces, or only its displacements when it has any.
pub fn append_solid(
    vertices: &mut Vec<DVec3>,
    triangles: &mut Vec<[u32; 3]>,
    geom: &SolidGeom,
    disps: &[Option<Arc<DispMesh>>],
    no_physics: impl Fn(usize) -> bool,
) {
    let plain = disps.iter().all(Option::is_none);
    for face in &geom.faces {
        if let Some(Some(disp)) = disps.get(face.side_index) {
            if !no_physics(face.side_index) {
                append_mesh(
                    vertices,
                    triangles,
                    &disp.positions,
                    disp.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]),
                );
            }
        } else if plain {
            append_mesh(vertices, triangles, &face.vertices, face.triangles().map(|t| t.map(|v| v as u32)));
        }
    }
}

/// One convex part per brush, around `center`.
pub fn brush_parts<'a>(geoms: impl Iterator<Item = &'a SolidGeom>, center: DVec3) -> Vec<ConvexPart> {
    geoms
        .map(|geom| ConvexPart {
            points: geom.faces.iter().flat_map(|face| face.vertices.iter().map(|p| *p - center)).collect(),
            transform: Transform::default(),
        })
        .collect()
}

pub fn water_volume(geom: &SolidGeom) -> hp_physics::WaterVolume {
    hp_physics::WaterVolume {
        planes: geom.faces.iter().map(|face| (face.plane.normal, face.plane.dist)).collect(),
        bounds: [geom.aabb.min, geom.aabb.max],
        density: 1000.0,
    }
}

/// What the `.phy` file of a model says.
#[derive(Clone, Debug)]
pub struct ModelBody {
    pub collision: hp_mdl::CollisionModel,
    pub mass: f64,
    pub damping: f64,
    pub angular_damping: f64,
}

pub fn load_model(fs: &hp_fs::GameFs, path: &str) -> Option<ModelBody> {
    let phy = fs.read(&hp_mdl::phy_path(path))?;
    let collision = match fs.read(path) {
        Some(mdl) => hp_mdl::parse_phy_for_model(&phy, &mdl, hp_mdl::Pose::FirstSequence),
        None => hp_mdl::parse_phy(&phy),
    }
    .ok()?;
    let solids: Vec<hp_kv::Block> = hp_ragdoll::metadata(&phy)
        .map(|root| root.children.into_iter().filter(|b| b.name.eq_ignore_ascii_case("solid")).collect())
        .unwrap_or_default();
    let number = |b: &hp_kv::Block, key: &str| b.get_parsed::<f64>(key).filter(|v| v.is_finite() && *v >= 0.0);
    let mass: f64 = solids.iter().filter_map(|b| number(b, "mass")).sum();
    Some(ModelBody {
        collision,
        mass: if mass > 0.0 { mass } else { 10.0 },
        damping: solids.first().and_then(|b| number(b, "damping")).unwrap_or(0.0),
        angular_damping: solids.first().and_then(|b| number(b, "rotdamping")).unwrap_or(0.0),
    })
}

pub fn model_parts(collision: &hp_mdl::CollisionModel, scale: f64) -> Vec<ConvexPart> {
    let mut parts = Vec::new();
    for solid in &collision.solids {
        let all = solid.ledges.is_empty().then_some(&solid.triangles[..]);
        let pieces = solid.ledges.iter().filter_map(|range| solid.triangles.get(range.clone()));
        for triangles in all.into_iter().chain(pieces) {
            let points = triangles
                .iter()
                .flat_map(|t| t.iter())
                .filter_map(|i| solid.vertices.get(*i as usize))
                .map(|p| DVec3::from(p.map(f64::from)) * scale)
                .collect();
            parts.push(ConvexPart { points, transform: Transform::default() });
        }
    }
    parts
}

pub fn append_model(
    vertices: &mut Vec<DVec3>,
    triangles: &mut Vec<[u32; 3]>,
    collision: &hp_mdl::CollisionModel,
    matrix: DMat4,
    scale: f64,
) {
    for solid in &collision.solids {
        let points: Vec<_> =
            solid.vertices.iter().map(|p| matrix.transform_point3(DVec3::from(p.map(f64::from)) * scale)).collect();
        append_mesh(vertices, triangles, &points, solid.piece_triangles().copied());
    }
}

pub fn placement(entity: &Entity) -> Transform {
    Transform {
        position: entity.origin().filter(|p| p.is_finite()).unwrap_or(DVec3::ZERO),
        rotation: hp_geom::angles_to_quat(entity.angles().filter(|p| p.is_finite()).unwrap_or(DVec3::ZERO)),
    }
}

pub fn matrix(t: Transform) -> DMat4 {
    DMat4::from_rotation_translation(t.rotation, t.position)
}

pub fn transform(matrix: DMat4) -> Transform {
    let (_, rotation, position) = matrix.to_scale_rotation_translation();
    Transform { position, rotation }
}

pub fn model_scale(entity: &Entity) -> f64 {
    entity
        .get("modelscale")
        .or_else(|| entity.get("uniformscale"))
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(1.0)
        .min(10000.0)
}

/// The `massScale` key; 0 and nonsense mean the model's own mass, like in the game.
pub fn mass_scale(entity: &Entity) -> f64 {
    let scale = entity.get("massScale").and_then(|s| s.trim().parse::<f64>().ok());
    scale.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0)
}

/// A ragdoll in the simulation.
#[derive(Clone)]
pub struct Ragdoll {
    pub entity: u32,
    pub rig: Arc<hp_ragdoll::Rig>,
    pub bodies: Vec<u64>,
    pub scale: f64,
    pub initial: DMat4,
}

impl Ragdoll {
    pub fn poses(&self, simulation: &Simulation) -> Option<Vec<DMat4>> {
        self.bodies
            .iter()
            .map(|id| {
                let transform = simulation.transform(*id)?;
                Some(DMat4::from_scale_rotation_translation(
                    DVec3::splat(self.scale),
                    transform.rotation,
                    transform.position,
                ))
            })
            .collect()
    }

    /// World matrices for the bones of the model.
    pub fn bones(&self, simulation: &Simulation) -> Option<Vec<hp_mdl::SkinMatrix>> {
        Some(self.rig.skin(self.initial, &self.poses(simulation)?))
    }

    /// Entity, `origin` and `angleOverride` that keep the pose in a map.
    pub fn saved(&self, simulation: &Simulation) -> Option<(u32, String, String)> {
        let origin = simulation.transform(*self.bodies.first()?)?.position;
        let angles: Option<Vec<_>> = self
            .rig
            .body_order()
            .iter()
            .map(|index| {
                let rotation = simulation.transform(self.bodies[*index])?.rotation;
                Some(format!("{index},{}", hp_vmf::fmt_vec3(hp_geom::quat_to_angles(rotation))))
            })
            .collect();
        Some((self.entity, hp_vmf::fmt_vec3(origin), angles?.join(",")))
    }
}

/// Puts a ragdoll into the simulation, its bodies at `poses` and numbered from `first`.
pub fn spawn_ragdoll(
    entity: &Entity,
    rig: Arc<hp_ragdoll::Rig>,
    initial: DMat4,
    poses: &[DMat4],
    first: u64,
    simulation: &mut Simulation,
) -> Result<Ragdoll, String> {
    let scale = model_scale(entity);
    let mass_scale = mass_scale(entity);
    let mut bodies = Vec::new();
    for (body, pose) in rig.bodies.iter().zip(poses) {
        let id = first + bodies.len() as u64;
        let parts = body
            .parts
            .iter()
            .map(|part| ConvexPart {
                points: part.iter().map(|p| *p * scale).collect(),
                transform: Transform::default(),
            })
            .collect();
        simulation
            .add_body(&Body {
                id,
                transform: transform(*pose),
                parts,
                mass: body.mass * mass_scale,
                friction: 0.8,
                restitution: 0.0,
            })
            .map_err(|e| e.to_string())?;
        simulation.set_damping(id, body.damping, body.angular_damping);
        bodies.push(id);
    }
    for joint in &rig.joints {
        let (parent_frame, child_frame) = rig.joint_frames(joint, scale);
        simulation
            .add_joint(&hp_physics::Joint {
                parent: bodies[joint.parent],
                child: bodies[joint.child],
                parent_frame: transform(parent_frame),
                child_frame: transform(child_frame),
                limits: joint.limits,
                friction: joint.friction,
            })
            .map_err(|e| e.to_string())?;
    }
    for &(a, b) in &rig.disabled_collisions {
        simulation.disable_collision_pair(bodies[a], bodies[b]);
    }
    Ok(Ragdoll { entity: entity.id, rig, bodies, scale, initial })
}

/// Where a map ragdoll starts: its entity matrix and the matrix of every body.
pub fn ragdoll_placement(entity: &Entity, rig: &hp_ragdoll::Rig) -> (DMat4, Vec<DMat4>) {
    let at = placement(entity);
    let initial = DMat4::from_scale_rotation_translation(DVec3::splat(model_scale(entity)), at.rotation, at.position);
    (initial, rig.body_poses(initial, entity.get("angleOverride").unwrap_or("")))
}

/// The ragdoll as collision that stays where it is.
pub fn append_ragdoll(
    vertices: &mut Vec<DVec3>,
    triangles: &mut Vec<[u32; 3]>,
    rig: &hp_ragdoll::Rig,
    poses: &[DMat4],
) {
    for (body, pose) in rig.bodies.iter().zip(poses) {
        for part in &body.parts {
            let points: Vec<_> = part.iter().map(|point| pose.transform_point3(*point)).collect();
            append_mesh(
                vertices,
                triangles,
                &points,
                (0..points.len() as u32 / 3).map(|i| [i * 3, i * 3 + 1, i * 3 + 2]),
            );
        }
    }
}

pub fn non_solid_material(material: &str) -> bool {
    matches!(
        material.to_ascii_lowercase().as_str(),
        "tools/toolstrigger"
            | "tools/toolsskip"
            | "tools/toolshint"
            | "tools/toolsfog"
            | "tools/toolsareaportal"
            | "tools/toolsoccluder"
            | "tools/toolsinvisibleladder"
            | "tools/toolsorigin"
            | "tools/toolsplayerclip"
            | "tools/toolsnpcclip"
    )
}

/// Brush entities that things bump into, whatever their state.
pub fn solid_class(class: &str) -> bool {
    let class = class.to_ascii_lowercase();
    !(class.starts_with("trigger_")
        || class.starts_with("env_")
        || class.starts_with("func_areaportal")
        || matches!(
            class.as_str(),
            "func_illusionary"
                | "func_occluder"
                | "func_dustmotes"
                | "func_dustcloud"
                | "func_precipitation"
                | "func_smokevolume"
                | "func_viscluster"
                | "func_ladder"
        ))
}

/// Solid when the map starts.
pub fn solid_entity(entity: &Entity) -> bool {
    solid_class(&entity.classname)
        && !(entity.classname.eq_ignore_ascii_case("func_brush")
            && (entity.get("Solidity") == Some("1")
                || (entity.get("Solidity").is_none_or(|v| v == "0") && entity.get("StartDisabled") == Some("1"))))
}

/// Water by its material or by the contents of its sides.
pub fn is_water(solid: &hp_vmf::Solid, fs: Option<&hp_fs::GameFs>) -> bool {
    solid.sides.iter().any(|side| {
        side.extra_props.iter().any(|(key, value)| {
            key.eq_ignore_ascii_case("contents") && value.parse::<u32>().is_ok_and(|mask| mask & 32 != 0)
        }) || fs.and_then(|fs| fs.material(&side.material)).is_some_and(|mat| mat.is_water())
    })
}
