//! What the analysis works on: a cheap copy of the document (geometry stays behind `Arc`s), split into the
//! playable world and the sky room.

use std::sync::Arc;

use glam::{DMat3, DVec3};
use hp_geom::{Aabb, DispMesh, SolidGeom};

use super::{PlacedInstance, SkyAlignError, SkyAlignOptions, SkySpace};
use crate::{Document, FaceRef, Id, ObjRef, Owner, PickOptions};

/// What a face means here, from its material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mat {
    /// Tool textures (nodraw, clips, triggers ...) and cloud sheets: not there.
    None,
    /// `tools/toolsskybox*`: the 2D sky and the 3D sky show through it.
    Sky,
    Water,
    Solid,
}

pub(super) fn classify(material: &str, water: WaterFn<'_>) -> Mat {
    let m = material.trim().replace('\\', "/").to_ascii_lowercase();
    if m.contains("toolsskybox") {
        return Mat::Sky;
    }
    if m.is_empty() || (m.starts_with("tools/") && !m.contains("toolsblack")) {
        return Mat::None;
    }
    let name = m.rsplit('/').next().unwrap_or(&m);
    if name.contains("cloud") {
        return Mat::None;
    }
    if water(&m) { Mat::Water } else { Mat::Solid }
}

/// Is this material (lower case, forward slashes) a water surface? `hp_app::sky_align` asks the material itself.
pub type WaterFn<'a> = &'a dyn Fn(&str) -> bool;

/// The guess from the name alone, for callers without materials.
pub fn water_by_name(m: &str) -> bool {
    m.contains("water") && !m.contains("waterfall") && !m.contains("underwater")
}

/// One brush without displacements.
#[derive(Clone, Debug)]
pub(super) struct Brush {
    pub obj: ObjRef,
    pub geom: Arc<SolidGeom>,
    /// Per face of `geom`.
    pub mats: Vec<Mat>,
}

/// One displacement face.
#[derive(Clone, Debug)]
pub(super) struct Tile {
    pub face: FaceRef,
    pub mesh: Arc<DispMesh>,
    pub power: u32,
    /// Part of a func_instance: cannot be edited from this map.
    pub in_instance: Option<Id>,
}

impl Tile {
    pub fn obj(&self) -> ObjRef {
        self.in_instance.map_or(ObjRef::Solid(self.face.solid), ObjRef::Entity)
    }
}

/// A model in the sky room (sky room coordinates).
#[derive(Clone, Debug)]
pub(super) struct SkyProp {
    pub obj: ObjRef,
    pub in_instance: bool,
    pub model: String,
    pub body: u32,
    pub origin: DVec3,
    pub rot: DMat3,
    pub scale: f64,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Part {
    pub tiles: Vec<Tile>,
    pub brushes: Vec<Brush>,
}

/// A copy of everything [`super::analyse`] needs. `Send`.
#[derive(Clone, Debug)]
pub struct SkyScene {
    pub camera: Id,
    pub space: SkySpace,
    /// The closed sky room, in the room.
    pub room: Option<Aabb>,
    pub(super) angles_ignored: bool,
    pub(super) bad_scale: bool,
    pub(super) world: Part,
    pub(super) sky: Part,
    pub(super) props: Vec<SkyProp>,
    /// Sky props (by model folder) just outside the room.
    pub(super) strays: Vec<(ObjRef, DVec3)>,
    /// Models of the map itself, and where its player starts.
    pub(super) world_props: Vec<SkyProp>,
    pub(super) starts: Vec<DVec3>,
}

struct SolidIn<'a> {
    solid: &'a hp_vmf::Solid,
    geom: Arc<SolidGeom>,
    disp: Vec<Option<Arc<DispMesh>>>,
    instance: Option<Id>,
}

fn add_solid(part: &mut Part, s: &SolidIn<'_>, water: WaterFn<'_>) {
    if s.solid.sides.iter().any(|x| x.disp.is_some()) {
        for (i, side) in s.solid.sides.iter().enumerate() {
            let (Some(d), Some(Some(mesh))) = (&side.disp, s.disp.get(i)) else { continue };
            if classify(&side.material, water) != Mat::None {
                part.tiles.push(Tile {
                    face: FaceRef::new(s.solid.id, i),
                    mesh: Arc::clone(mesh),
                    power: d.power,
                    in_instance: s.instance,
                });
            }
        }
        return;
    }
    let mats: Vec<Mat> = s
        .geom
        .faces
        .iter()
        .map(|f| s.solid.sides.get(f.side_index).map_or(Mat::None, |x| classify(&x.material, water)))
        .collect();
    if mats.iter().any(|m| *m != Mat::None) {
        let obj = s.instance.map_or(ObjRef::Solid(s.solid.id), ObjRef::Entity);
        part.brushes.push(Brush { obj, geom: Arc::clone(&s.geom), mats });
    }
}

fn number(e: &hp_vmf::Entity, key: &str) -> Option<f64> {
    e.get(key).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
}

fn sky_prop(e: &hp_vmf::Entity, obj: ObjRef, in_instance: bool) -> Option<SkyProp> {
    if !e.classname.to_ascii_lowercase().starts_with("prop_") {
        return None;
    }
    let model = e.get("model")?.trim().replace('\\', "/").to_ascii_lowercase();
    if !model.ends_with(".mdl") {
        return None;
    }
    let origin = e.origin().filter(|o| o.is_finite())?;
    let angles = e.angles().filter(|a| a.is_finite()).unwrap_or(DVec3::ZERO);
    let scale = number(e, "modelscale").or_else(|| number(e, "uniformscale")).filter(|s| *s > 0.0).unwrap_or(1.0);
    let body = number(e, "body").unwrap_or(0.0).clamp(0.0, f64::from(u32::MAX)) as u32;
    Some(SkyProp { obj, in_instance, model, body, origin, rot: DMat3::from_quat(hp_geom::angles_to_quat(angles)), scale })
}

fn looks_like_sky_model(model: &str) -> bool {
    model.contains("props_skybox") || model.contains("skybox") || model.rsplit('/').next().is_some_and(|n| n.starts_with("sky"))
}

/// The air of the sky room: from the camera to the first tools/toolsskybox face each way (the first world
/// brush where there is none). Unlike the bounds of [`crate::sky::find_sky_room`] this never takes the size of a
/// brush that is larger than the room, such as the ceiling of the map under a room without a sky floor.
pub(super) fn room_of(doc: &Document, camera: DVec3) -> Option<Aabb> {
    let hit = |dir: DVec3, sky: bool| {
        let filter = |o: ObjRef| {
            let ObjRef::Solid(id) = o else { return false };
            doc.scene().solid(id).is_some_and(|n| {
                if sky {
                    n.solid.sides.iter().any(|s| s.material.to_ascii_lowercase().contains("toolsskybox"))
                } else {
                    n.owner == Owner::World && !n.has_disp()
                }
            })
        };
        let opts = PickOptions {
            include_solids: true,
            include_entities: false,
            ignore_hidden: false,
            max_distance: 32768.0,
            filter: Some(&filter),
            ..PickOptions::default()
        };
        doc.pick_ray(&hp_geom::Ray::new(camera, dir), &opts, &|_| None).map(|h| h.point.distance(camera))
    };
    let mut b = Aabb::new(camera, camera);
    for axis in 0..3 {
        for sign in [-1.0, 1.0] {
            let mut dir = DVec3::ZERO;
            dir[axis] = sign;
            b.extend(camera + dir * hit(dir, true).or_else(|| hit(dir, false))?);
        }
    }
    Some(b.expand(1.0))
}

/// Copies the ground, the sky room and its props out of the document. Objects hidden in the editor are left
/// out, like in a compile.
pub fn collect(
    doc: &Document,
    opts: &SkyAlignOptions,
    instances: &[PlacedInstance],
    water: WaterFn<'_>,
) -> Result<SkyScene, SkyAlignError> {
    let cams = crate::sky::sky_cameras(doc);
    let c = match opts.camera {
        Some(id) => cams.iter().find(|c| c.id == id).ok_or(SkyAlignError::NotASkyCamera)?,
        None => cams.last().ok_or(SkyAlignError::NoSkyCamera)?,
    };
    let space = SkySpace { camera: c.origin, scale: f64::from(c.scale) };
    let scene = doc.scene();
    let angles_ignored = scene.entity(c.id).and_then(|n| n.entity.angles()).is_some_and(|a| a.length() > 0.01);
    let room = room_of(doc, c.origin);
    let others: Vec<Aabb> = cams
        .iter()
        .filter(|o| o.id != c.id)
        .filter_map(|o| room_of(doc, o.origin))
        .filter(|b| room.is_none_or(|r| !r.contains_point(b.center())))
        .collect();
    // An open room: what lies around the camera, as far as a full-size map would reach in it.
    let area = room.unwrap_or_else(|| {
        Aabb::new(c.origin, c.origin).expand((16384.0 / space.scale).max(256.0))
    });
    let mut out = SkyScene {
        camera: c.id,
        space,
        room,
        angles_ignored,
        bad_scale: !c.scale_valid,
        world: Part::default(),
        sky: Part::default(),
        props: Vec::new(),
        strays: Vec::new(),
        world_props: Vec::new(),
        starts: Vec::new(),
    };
    let mut place = |s: &SolidIn<'_>, b: &Aabb| {
        if b.is_empty() {
            return;
        }
        let p = b.center();
        // Sky ground sunk under the map often goes through the floor of the room; as long as it reaches into the
        // room it is drawn. What lies wholly below the floor is in the void: nobody sees it.
        let sunk = s.disp.iter().any(Option::is_some)
            && b.intersects(&area)
            && area.contains_point(p.with_z(area.center().z));
        if area.contains_point(p) || sunk {
            add_solid(&mut out.sky, s, water);
        } else if !others.iter().any(|o| o.contains_point(p)) {
            add_solid(&mut out.world, s, water);
        }
    };
    for (id, n) in scene.solids() {
        if !doc.is_solid_visible(*id) {
            continue;
        }
        let s = SolidIn { solid: &n.solid, geom: Arc::clone(&n.geom), disp: n.disp.clone(), instance: None };
        place(&s, &n.bounds);
    }
    for inst in instances {
        if !doc.is_entity_visible(inst.entity) {
            continue;
        }
        for solid in &inst.solids {
            let geom = hp_geom::build_solid(&solid.sides);
            let disp: Vec<Option<Arc<DispMesh>>> = solid
                .sides
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let d = s.disp.as_ref()?;
                    hp_geom::build_disp(&geom.face_for_side(i)?.vertices, d).map(Arc::new)
                })
                .collect();
            let b = geom.aabb;
            place(&SolidIn { solid, geom: Arc::new(geom), disp, instance: Some(inst.entity) }, &b);
        }
    }
    let near = area.expand(area.size().max_element() * 0.25);
    let mut prop = |e: &hp_vmf::Entity, obj: ObjRef, in_instance: bool| {
        let Some(p) = sky_prop(e, obj, in_instance) else { return };
        if area.contains_point(p.origin) {
            out.props.push(p);
        } else if room.is_some() && near.contains_point(p.origin) && looks_like_sky_model(&p.model) {
            out.strays.push((obj, p.origin));
        } else {
            out.world_props.push(p);
        }
    };
    for (id, n) in scene.entities() {
        if !scene.is_brush_entity(*id) && doc.is_entity_visible(*id) {
            prop(&n.entity, ObjRef::Entity(*id), false);
        }
    }
    for inst in instances {
        if doc.is_entity_visible(inst.entity) {
            for e in &inst.entities {
                prop(e, ObjRef::Entity(inst.entity), true);
            }
        }
    }
    out.starts = scene
        .entities()
        .values()
        .filter(|n| n.entity.classname.to_ascii_lowercase().starts_with("info_player_"))
        .filter_map(|n| n.entity.origin())
        .filter(|o| !area.contains_point(*o))
        .collect();
    Ok(out)
}
