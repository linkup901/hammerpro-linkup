use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glam::{DMat4, DVec3};
use hp_app::AppState;
use hp_editor::{ObjRef, Owner};
use hp_geom::{DispMesh, SolidGeom};
use hp_physics::{Body, Simulation, Transform};
use hp_scenephys::build::{
    self, append_model, append_solid, brush_parts, load_model, mass_scale, model_parts, model_scale,
    non_solid_material, placement, solid_entity, water_volume,
};

use crate::{Binding, Ragdoll, Session, engine_settings};

struct Brush {
    id: u32,
    owner: Owner,
    geom: Arc<SolidGeom>,
    disps: Vec<Option<Arc<DispMesh>>>,
    no_physics: Vec<bool>,
    materials: Vec<String>,
    water_contents: bool,
}

pub struct Snapshot {
    brushes: Vec<Brush>,
    entities: Vec<hp_vmf::Entity>,
    selected: HashSet<ObjRef>,
    fs: Option<hp_fs::GameFs>,
    settings: hp_app::settings::PhysicsSettings,
}

impl Snapshot {
    pub fn capture(state: &AppState) -> Self {
        let scene = state.doc.scene();
        let selected = state
            .doc
            .selected_objects()
            .into_iter()
            .map(|obj| match obj {
                ObjRef::Solid(id) => match scene.solid(id).map(|n| n.owner) {
                    Some(Owner::Entity(owner)) => ObjRef::Entity(owner),
                    _ => obj,
                },
                _ => obj,
            })
            .collect();
        Self {
            brushes: scene
                .solids()
                .values()
                .map(|node| Brush {
                    id: node.solid.id,
                    owner: node.owner,
                    geom: Arc::clone(&node.geom),
                    disps: node.disp.clone(),
                    no_physics: node
                        .solid
                        .sides
                        .iter()
                        .map(|side| {
                            side.disp.as_ref().is_some_and(|disp| disp.flags & hp_geom::DISP_FLAG_NO_PHYSICS != 0)
                        })
                        .collect(),
                    materials: node.solid.sides.iter().map(|side| side.material.clone()).collect(),
                    water_contents: node.solid.sides.iter().any(|side| {
                        side.extra_props.iter().any(|(key, value)| {
                            key.eq_ignore_ascii_case("contents")
                                && value.parse::<u32>().is_ok_and(|mask| mask & 32 != 0)
                        })
                    }),
                })
                .collect(),
            entities: scene.entities().values().map(|n| n.entity.clone()).collect(),
            selected,
            fs: state.assets.fs().cloned(),
            settings: state.settings.physics,
        }
    }

    pub fn build(self, cancel: &AtomicBool) -> Result<Session, String> {
        let mut simulation = Simulation::new(engine_settings(self.settings));
        let mut bindings = Vec::new();
        let mut ragdolls = Vec::new();
        let mut skipped = Vec::new();
        let entities: HashMap<_, _> = self.entities.iter().map(|e| (e.id, e)).collect();
        let mut dynamic: HashMap<ObjRef, Vec<&Brush>> = HashMap::new();
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for brush in &self.brushes {
            if cancel.load(Ordering::Relaxed) {
                return Err(String::new());
            }
            if let Owner::Entity(id) = brush.owner
                && entities.get(&id).is_none_or(|entity| !solid_entity(entity))
            {
                continue;
            }
            let obj = match brush.owner {
                Owner::World => ObjRef::Solid(brush.id),
                Owner::Entity(id) => ObjRef::Entity(id),
            };
            let water = brush.water_contents
                || brush
                    .materials
                    .iter()
                    .any(|name| self.fs.as_ref().and_then(|fs| fs.material(name)).is_some_and(|mat| mat.is_water()));
            if water {
                simulation.add_water(water_volume(&brush.geom)).map_err(|error| error.to_string())?;
                continue;
            }
            if brush.materials.iter().all(|name| non_solid_material(name)) {
                continue;
            }
            if self.selected.contains(&obj) && brush.disps.iter().all(Option::is_none) {
                dynamic.entry(obj).or_default().push(brush);
            } else {
                append_solid(&mut vertices, &mut triangles, &brush.geom, &brush.disps, |side| {
                    brush.no_physics.get(side).copied().unwrap_or(false)
                });
            }
        }
        let mut dynamic: Vec<_> = dynamic.into_iter().collect();
        dynamic.sort_by_key(|(obj, _)| *obj);
        for (obj, brushes) in dynamic {
            let center = hp_geom::Aabb::from_points(
                brushes.iter().flat_map(|b| b.geom.faces.iter().flat_map(|face| face.vertices.iter().copied())),
            )
            .center();
            let parts = brush_parts(brushes.iter().map(|brush| &*brush.geom), center);
            let transform = Transform { position: center, ..Default::default() };
            let id = simulation.body_count() as u64;
            simulation
                .add_body(&Body { id, transform, parts, mass: 10.0, friction: 0.8, restitution: 0.0 })
                .map_err(|error| error.to_string())?;
            bindings.push(Binding { id, obj, initial: DMat4::from_translation(center) });
        }
        let mut models = HashMap::new();
        let mut rigs = HashMap::new();
        for entity in &self.entities {
            if cancel.load(Ordering::Relaxed) {
                return Err(String::new());
            }
            if !entity.classname.to_ascii_lowercase().starts_with("prop_") && entity.classname != "physics_prop_ragdoll"
            {
                continue;
            }
            let Some(path) = entity.get("model").filter(|path| path.to_ascii_lowercase().ends_with(".mdl")) else {
                continue;
            };
            let obj = ObjRef::Entity(entity.id);
            let selected = self.selected.contains(&obj);
            if !selected && entity.get("solid").is_some_and(|s| s.trim() == "0") {
                continue;
            }
            if matches!(entity.classname.to_ascii_lowercase().as_str(), "prop_ragdoll" | "physics_prop_ragdoll") {
                let body = entity.get("body").and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                let rig = rigs.entry((path.to_ascii_lowercase(), body)).or_insert_with(|| {
                    let fs = self.fs.as_ref()?;
                    hp_ragdoll::Rig::load(path, |path| fs.read(path), body).ok().map(Arc::new)
                });
                if let Some(rig) = rig {
                    if let Some(ragdoll) =
                        add_ragdoll(entity, Arc::clone(rig), selected, &mut simulation, &mut vertices, &mut triangles)?
                    {
                        ragdolls.push(ragdoll);
                    }
                } else if selected {
                    skipped.push(path.to_owned());
                }
                continue;
            }
            let data = models.entry(path.to_ascii_lowercase()).or_insert_with(|| {
                let fs = self.fs.as_ref()?;
                load_model(fs, path)
            });
            let Some(model) = data else {
                if selected {
                    skipped.push(path.to_owned());
                }
                continue;
            };
            let scale = model_scale(entity);
            let transform = placement(entity);
            let matrix = build::matrix(transform);
            if selected {
                let parts = model_parts(&model.collision, scale);
                let id = simulation.body_count() as u64;
                simulation
                    .add_body(&Body {
                        id,
                        transform,
                        parts,
                        mass: model.mass * mass_scale(entity),
                        friction: 0.8,
                        restitution: 0.0,
                    })
                    .map_err(|error| error.to_string())?;
                bindings.push(Binding { id, obj, initial: matrix });
            } else {
                append_model(&mut vertices, &mut triangles, &model.collision, matrix, scale);
            }
        }
        if !triangles.is_empty() {
            simulation.add_static_mesh(&vertices, &triangles).map_err(|error| error.to_string())?;
        }
        simulation.prepare();
        Ok(Session { simulation, bindings, ragdolls, skipped })
    }
}

pub(super) fn add_ragdoll(
    entity: &hp_vmf::Entity,
    rig: Arc<hp_ragdoll::Rig>,
    selected: bool,
    simulation: &mut Simulation,
    vertices: &mut Vec<DVec3>,
    triangles: &mut Vec<[u32; 3]>,
) -> Result<Option<Ragdoll>, String> {
    let (initial, poses) = build::ragdoll_placement(entity, &rig);
    if !selected {
        build::append_ragdoll(vertices, triangles, &rig, &poses);
        return Ok(None);
    }
    let first = simulation.body_count() as u64;
    build::spawn_ragdoll(entity, rig, initial, &poses, first, simulation).map(Some)
}
