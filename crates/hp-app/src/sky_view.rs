//! CSEET: the 3D skybox alignment check, the part every view shares: "Sky in place" (the 3D skybox drawn scaled up
//! where the player sees it, instead of as a background) and picking the sky objects drawn that way.
//!
//! A world point P is seen at `camera + P / scale` in the sky room, so a sky point S stands at `(S - camera) * scale`.

use std::sync::Arc;

use glam::DVec3;
use hp_editor::sky::SkyRoom;
use hp_editor::{Hit, Id, ObjRef, PickOptions};
use hp_geom::Ray;

use crate::AppState;

/// The tint of the sky drawn in place (blue: no usual terrain or tree colour, and safe for colour-blind eyes).
pub const TINT: [f32; 3] = [0.30, 0.62, 1.0];

/// How far the 3D view draws while the sky is in place: a sky room of 2048 units is 32768 units wide in place.
pub const IN_PLACE_FAR: f64 = 262_144.0;

/// The previewed (else the game's) sky camera and its room.
#[derive(Clone, Debug)]
pub struct ShownSky {
    pub camera: Id,
    pub origin: DVec3,
    pub scale: f64,
    pub room: SkyRoom,
}

impl ShownSky {
    /// Where a point of the sky room stands around the map.
    pub fn to_world(&self, sky: DVec3) -> DVec3 {
        (sky - self.origin) * self.scale
    }

    /// Where the sky room shows a point of the world.
    pub fn to_sky(&self, world: DVec3) -> DVec3 {
        self.origin + world / self.scale
    }
}

type RoomKey = (u64, usize, usize, Option<Id>);

/// The room of the shown sky camera, looked up once per change of the map.
#[derive(Debug, Default)]
pub struct RoomCache(parking_lot::Mutex<Option<(RoomKey, Option<Arc<ShownSky>>)>>);

pub fn in_place_tint(state: &AppState) -> [f32; 4] {
    [TINT[0], TINT[1], TINT[2], state.settings.sky_align.tint()]
}

fn find_shown_sky(state: &AppState) -> Option<ShownSky> {
    let doc = &state.doc;
    let id = crate::runtime::render::previewed_sky_camera(state).or_else(|| hp_editor::sky::game_sky_camera(doc))?;
    let cam = hp_editor::sky::sky_camera_of(&doc.scene().entity(id)?.entity)?;
    let room = hp_editor::sky::find_sky_room(doc, cam.origin)?;
    Some(ShownSky { camera: id, origin: cam.origin, scale: f64::from(cam.scale), room })
}

impl AppState {
    /// "Sky in place" is on in the editor's 3D views. The player view keeps the game's own look.
    pub fn sky_in_place(&self) -> bool {
        self.settings.sky_align.in_place && !self.runtime.lab.player.active
    }

    pub fn shown_sky(&self) -> Option<Arc<ShownSky>> {
        let scene = self.doc.scene();
        let key = (self.doc.revision(), scene.solids().len(), scene.entities().len(), self.runtime.render.sky_camera);
        let mut cache = self.runtime.sky_align.room.0.lock();
        if let Some((k, room)) = cache.as_ref()
            && *k == key
        {
            return room.clone();
        }
        let room = find_shown_sky(self).map(Arc::new);
        *cache = Some((key, room.clone()));
        room
    }

    /// What a click of the Select tool can take: the picks of the 3D view and, while the sky is in place, the real
    /// objects of the sky room behind what is drawn. Nearest first; at the same spot the world comes first.
    /// `t` and `point` are where the hit is seen, in world units.
    pub fn select_pick_all(&self, ray: &Ray) -> Vec<Hit> {
        let mut hits = self.view_pick_all(ray, &PickOptions::default());
        if !self.sky_in_place() {
            return hits;
        }
        let Some(sky) = self.shown_sky() else { return hits };
        let in_sky = Ray::new(sky.to_sky(ray.origin), ray.dir);
        let scene = self.doc.scene();
        let drawn = |o: ObjRef| match o {
            ObjRef::Solid(id) => sky.room.solids.contains(&id),
            ObjRef::Entity(id) => {
                sky.room.entities.contains(&id)
                    && scene.entity(id).is_some_and(|n| n.entity.classname.to_ascii_lowercase().starts_with("prop_"))
            }
        };
        let found = self.view_pick_all(&in_sky, &PickOptions { filter: Some(&drawn), ..PickOptions::default() });
        hits.extend(found.into_iter().map(|h| Hit { t: h.t * sky.scale, point: sky.to_world(h.point), ..h }));
        hits.sort_by(|a, b| a.t.total_cmp(&b.t));
        hits
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn block(min: [f64; 3], max: [f64; 3], material: &str) -> String {
        let (a, b) = (min, max);
        let planes = [
            ([a[0], b[1], b[2]], [b[0], b[1], b[2]], [b[0], a[1], b[2]]),
            ([a[0], a[1], a[2]], [b[0], a[1], a[2]], [b[0], b[1], a[2]]),
            ([a[0], b[1], b[2]], [a[0], a[1], b[2]], [a[0], a[1], a[2]]),
            ([b[0], b[1], a[2]], [b[0], a[1], a[2]], [b[0], a[1], b[2]]),
            ([b[0], b[1], b[2]], [a[0], b[1], b[2]], [a[0], b[1], a[2]]),
            ([b[0], a[1], a[2]], [a[0], a[1], a[2]], [a[0], a[1], b[2]]),
        ];
        let p = |v: [f64; 3]| format!("({} {} {})", v[0], v[1], v[2]);
        let sides: String = planes
            .iter()
            .map(|(x, y, z)| {
                format!(
                    "side {{ \"plane\" \"{} {} {}\" \"material\" \"{material}\" \"uaxis\" \"[1 0 0 0] 0.25\" \"vaxis\" \"[0 -1 0 0] 0.25\" }}\n",
                    p(*x), p(*y), p(*z)
                )
            })
            .collect();
        format!("solid {{\n{sides}}}\n")
    }

    /// A floor 1024 units wide with its top at z 0, and a sky room whose ground stands `high` world units above it
    /// and reaches 2048 units out.
    pub(crate) fn sky_map(high: f64) -> AppState {
        let sky = "TOOLS/TOOLSSKYBOX";
        let mut world = block([-512.0, -512.0, -16.0], [512.0, 512.0, 0.0], "DEV/FLOOR");
        let (r, z) = (136.0, -8000.0);
        world += &block([-128.0, -128.0, z - 4.0 + high / 16.0], [128.0, 128.0, z + high / 16.0], "DEV/SKYGROUND");
        for (a, b) in [
            ([-r, -r, z - 72.0], [r, r, z - 64.0]),
            ([-r, -r, z + 64.0], [r, r, z + 72.0]),
            ([-r, -r, z - 64.0], [-r + 8.0, r, z + 64.0]),
            ([r - 8.0, -r, z - 64.0], [r, r, z + 64.0]),
            ([-r + 8.0, -r, z - 64.0], [r - 8.0, -r + 8.0, z + 64.0]),
            ([-r + 8.0, r - 8.0, z - 64.0], [r - 8.0, r, z + 64.0]),
        ] {
            world += &block(a, b, sky);
        }
        let text = format!(
            "world {{ \"classname\" \"worldspawn\"\n{world}}}\nentity {{ \"id\" \"900\" \"classname\" \"sky_camera\" \"scale\" \"16\" \"origin\" \"0 0 {z}\" }}\n"
        );
        let mut state = crate::testing::test_state();
        state.doc = hp_editor::Document::from_map(hp_vmf::parse(&text).expect("vmf"));
        state
    }

    #[test]
    fn a_click_on_the_sky_in_place_takes_the_real_sky_brush() {
        let mut state = sky_map(64.0);
        let sky = state.shown_sky().expect("sky room");
        assert_eq!(sky.scale, 16.0);
        assert!((sky.to_world(sky.to_sky(DVec3::new(10.0, 20.0, 30.0))) - DVec3::new(10.0, 20.0, 30.0)).length() < 1e-6);
        let out = Ray::new(DVec3::new(1500.0, 0.0, 500.0), -DVec3::Z);
        assert!(!state.select_pick_all(&out).iter().any(|h| matches!(h.obj, ObjRef::Solid(id) if sky.room.solids.contains(&id)) && h.t < 1000.0));
        state.settings.sky_align.in_place = true;
        let hit = state.select_pick_all(&out).into_iter().next().expect("the sky ground is there");
        assert!((hit.point - DVec3::new(1500.0, 0.0, 64.0)).length() < 0.01, "{hit:?}");
        assert!(matches!(hit.obj, ObjRef::Solid(id) if sky.room.solids.contains(&id)));
        state.runtime.lab.player.active = true;
        assert!(!state.sky_in_place(), "the player view shows the game's own look");
    }

    #[test]
    fn the_world_wins_when_it_is_nearer() {
        let mut state = sky_map(-64.0);
        state.settings.sky_align.in_place = true;
        let sky = state.shown_sky().expect("sky room");
        let hits = state.select_pick_all(&Ray::new(DVec3::new(0.0, 0.0, 500.0), -DVec3::Z));
        assert!(matches!(hits[0].obj, ObjRef::Solid(id) if !sky.room.solids.contains(&id)), "{hits:?}");
    }
}
