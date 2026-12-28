//! CSEET Sequence Preview: entities shown where the running scene has them instead of where the map has them.
//!
//! A pose becomes a movement from the map placement, merged into the play transforms, so everything that already
//! follows a train or a door (models, brushes, sprites, lights, beams) follows an actor too. A pose that names a
//! sequence also gets a model of its own, skinned at exactly the cycle of the pose (see `animated.rs`).

use ahash::{AHashMap, AHashSet};
use glam::{DMat4, DVec3};
use hp_app::runtime::render::RenderDisplay;
use hp_app::state::ScenePlay;
use hp_editor::{Document, Id};
use hp_render::{ModelId, ObjectFlags, Renderer};
use hp_seq::actor::ActorPose;

use crate::AssetManager;
use crate::animated::Animated;
use crate::entities::{decal_object, entity_object, object_entity};
use crate::models::{entity_matrix, model_data_key};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Posed {
    pub origin: DVec3,
    pub angles: DVec3,
    /// From the map placement to the pose.
    pub delta: DMat4,
    pub sequence: Option<String>,
    pub cycle: f32,
    pub visible: bool,
}

#[derive(Default)]
pub(crate) struct Poses {
    wanted: Vec<ActorPose>,
    revision: Option<u64>,
    dirty: bool,
    pub map: AHashMap<Id, Posed>,
    /// Render objects of the entities that do not exist at this moment.
    pub hidden: AHashSet<u32>,
    /// The play transforms without the poses (trains, doors).
    pub play_base: AHashMap<Id, DMat4>,
    /// The models skinned for one entity each.
    pub models: AHashMap<Id, ModelId>,
    /// Posed models whose animations are still loading.
    pub waiting: usize,
    pub lights_dirty: bool,
    /// Their beams are built at the pose already.
    spotlights: AHashSet<Id>,
}

impl Poses {
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn hides(&self, id: Id) -> bool {
        self.map.get(&id).is_some_and(|p| !p.visible)
    }

    /// The movement of an effect that a posed entity shows as its own render object (a glow, a beam).
    pub fn effect(&self, object: u32) -> Option<&DMat4> {
        let id = object_entity(object).filter(|id| !self.spotlights.contains(id))?;
        self.map.get(&id).map(|p| &p.delta)
    }

    pub fn hides_object(&self, object: u32) -> bool {
        !self.hidden.is_empty() && self.hidden.contains(&object)
    }
}

/// One pose per entity. Copies of a template share its id: the first one that exists is shown.
fn by_entity(doc: &Document, poses: &[ActorPose]) -> AHashMap<Id, Posed> {
    let mut out: AHashMap<Id, Posed> = AHashMap::with_capacity(poses.len());
    for p in poses {
        if !p.origin.is_finite() || !p.angles.is_finite() {
            continue;
        }
        let Some(node) = doc.scene().entity(p.entity) else { continue };
        if out.get(&p.entity).is_some_and(|known| known.visible || !p.visible) {
            continue;
        }
        let key = |v: Option<DVec3>| v.filter(|v| v.is_finite()).unwrap_or(DVec3::ZERO);
        let placed = entity_matrix(key(node.entity.origin()), key(node.entity.angles()), 1.0);
        let posed = Posed {
            origin: p.origin,
            angles: p.angles,
            delta: entity_matrix(p.origin, p.angles, 1.0) * placed.inverse(),
            sequence: p.sequence.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned),
            cycle: if p.cycle.is_finite() { p.cycle } else { 0.0 },
            visible: p.visible,
        };
        out.insert(p.entity, posed);
    }
    out
}

impl AssetManager {
    pub(crate) fn set_scene_poses_impl(&mut self, play: &ScenePlay) {
        let p = &mut self.poses;
        if play.poses.is_empty() && p.wanted.is_empty()
            || p.revision == Some(play.revision) && p.wanted.len() == play.poses.len()
        {
            return;
        }
        p.revision = Some(play.revision);
        if p.wanted != play.poses {
            p.wanted.clone_from(&play.poses);
            p.dirty = true;
        }
    }

    /// The play transforms are those of the trains and doors, then the poses, which win.
    pub(crate) fn merge_play_transforms(&mut self) {
        let mut next = self.poses.play_base.clone();
        next.extend(self.poses.map.iter().map(|(id, p)| (*id, p.delta)));
        for (id, m) in &next {
            if self.play_transforms.get(id) != Some(m) {
                self.play_dirty.push(*id);
            }
        }
        for id in self.play_transforms.keys() {
            if !next.contains_key(id) {
                self.play_dirty.push(*id);
            }
        }
        self.play_transforms = next;
    }

    /// Takes the poses of this frame. `doc_changed`: the map placements they start from may be others now.
    pub(crate) fn sync_poses(
        &mut self,
        doc: &Document,
        renderer: &mut Renderer,
        display: &RenderDisplay,
        doc_changed: bool,
    ) {
        if !std::mem::take(&mut self.poses.dirty) && (self.poses.wanted.is_empty() || !doc_changed) {
            return;
        }
        let next = by_entity(doc, &self.poses.wanted);
        let old = std::mem::replace(&mut self.poses.map, next);
        let mut changed: Vec<Id> =
            self.poses.map.iter().filter(|(id, p)| old.get(id) != Some(p)).map(|(id, _)| *id).collect();
        changed.extend(old.keys().filter(|id| !self.poses.map.contains_key(id)));
        if changed.is_empty() && !doc_changed {
            return;
        }
        let scene = doc.scene();
        self.scene.instances_dirty = true;
        self.scene.sprites_dirty = true;
        self.poses.spotlights.clear();
        for id in self.poses.map.keys() {
            if scene.entity(*id).is_some_and(|n| crate::helpers::spotlights::is_spotlight(&n.entity.classname)) {
                self.poses.spotlights.insert(*id);
            }
        }
        let mut hidden = AHashSet::new();
        for (id, _) in self.poses.map.iter().filter(|(_, p)| !p.visible) {
            hidden.insert(entity_object(*id));
            hidden.extend(decal_object(*id));
            hidden.extend(self.scene.derived.owned(*id));
            hidden.extend(scene.entity_solid_ids(*id));
        }
        if hidden != self.poses.hidden {
            self.poses.hidden = hidden;
            self.play_hidden_dirty = true;
        }
        self.merge_play_transforms();
        for id in changed {
            let Some(node) = scene.entity(id) else { continue };
            let projector = node.entity.classname.eq_ignore_ascii_case(crate::projectors::PROJECTED_TEXTURE);
            let Some(state) = self.scene.ents.get(&id) else {
                self.poses.lights_dirty |= projector;
                continue;
            };
            self.poses.lights_dirty |= projector || state.desc.light.is_some();
            if state.model.is_none() {
                let (desc, filled) = (state.desc.clone(), state.sprite.is_none());
                self.upsert_entity_box(renderer, id, &desc, false, filled);
                renderer.set_object_wire_colors(entity_object(id), desc.color, desc.classic);
            }
            // A walking actor must not make the cubemaps render again every frame.
            let room = self.scene.env.room.as_ref();
            let mut flags = crate::scene::point_entity_flags(doc, id, room, display.prop_shadows);
            if self.poses.map.contains_key(&id) {
                flags |= ObjectFlags::NO_PROBE;
            }
            renderer.set_object_flags(entity_object(id), flags);
        }
    }

    /// The models of the actors that play a sequence, skinned at their cycle.
    pub(crate) fn posed_models(&mut self, renderer: &mut Renderer) {
        self.poses.waiting = 0;
        if self.poses.map.is_empty() {
            self.poses.models.clear();
            return;
        }
        let shown = self.scene.opts.is_some_and(|o| o.show_models);
        let mut list = Vec::new();
        for (id, p) in self.poses.map.iter().filter(|(_, p)| p.visible && shown) {
            let (Some(sequence), Some(state)) = (&p.sequence, self.scene.ents.get(id)) else { continue };
            let Some((path, skin)) = state.desc.model.as_ref().filter(|_| state.model.is_some()) else { continue };
            let still_key = model_data_key(path, state.desc.anim.as_deref());
            list.push((*id, path.clone(), *skin, state.desc.body, sequence.clone(), p.cycle, still_key));
        }
        let mut models = AHashMap::with_capacity(list.len());
        for (id, path, skin, body, sequence, cycle, still_key) in list {
            match self.posed_model(renderer, &path, skin, body, (id, &sequence, cycle), &still_key) {
                Animated::Model(model) => {
                    models.insert(id, model);
                }
                Animated::Waiting => self.poses.waiting += 1,
                Animated::Still => {}
            }
        }
        self.poses.models = models;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_walker as walker;
    use hp_app::state::SceneOptions;
    use hp_render::{Overlay, RenderMode, ViewKind, ViewParams};
    use std::time::{Duration, Instant};

    const SIZE: [u32; 2] = [320, 200];
    const FOV: f64 = 70.0;
    const DISTANCE: f64 = 300.0;

    fn assets(name: &str) -> AssetManager {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/hp-assets/scratch").join(name);
        let game = root.join("garrysmod");
        for (path, bytes) in walker::files() {
            let path = game.join(path);
            std::fs::create_dir_all(path.parent().expect("folder")).expect("create the folder");
            std::fs::write(path, bytes).expect("write the model");
        }
        std::fs::create_dir_all(game.join("materials")).expect("create the folder");
        let mut s = hp_app::settings::Settings::default();
        s.game.gmod_root = Some(root);
        s.game.mount_addons = false;
        s.game.mount_cfg = false;
        let mut am = AssetManager::new(&s);
        assert!(am.wait_until_mounted(Duration::from_secs(30)));
        am
    }

    fn opts(lighting_preview: bool) -> SceneOptions {
        SceneOptions {
            show_models: true,
            show_helpers: false,
            show_tool_textures: true,
            lighting_preview,
            model_lods: false,
        }
    }

    fn sync(am: &mut AssetManager, doc: &mut Document, r: &mut Renderer, play: &ScenePlay, lit: bool) {
        let start = Instant::now();
        loop {
            let ctx = egui::Context::default();
            am.begin_frame_impl(&ctx, None);
            am.set_scene_poses_impl(play);
            am.sync_scene_impl(doc, r, &opts(lit));
            let waits = hp_app::AssetsApi::models_waiting(am) > 0 || am.shared.queued() > 0;
            if !waits && start.elapsed() > Duration::from_millis(200) || start.elapsed() > Duration::from_secs(20) {
                assert!(!waits, "still loading");
                return;
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    fn shot(r: &mut Renderer) -> Vec<u8> {
        let view = ViewParams {
            game_pixel_grid: false,
            size: SIZE,
            kind: ViewKind::Perspective {
                eye: [-DISTANCE as f32, 0.0, 50.0],
                forward: [1.0, 0.0, 0.0],
                up: [0.0, 0.0, 1.0],
                fov_y_deg: FOV as f32,
                near: 4.0,
                far: 5000.0,
            },
            mode: RenderMode::Textured,
            grid: None,
            background: [0.0; 3],
            selection_color: [0.0; 4],
            show_sprites: false,
            show_models: true,
            msaa: false,
        };
        r.render_view(0, &view, &Overlay::default());
        r.read_view_rgba8(0).expect("read the picture").2
    }

    /// World y of the middle of what is drawn in the left (+y) and in the right half of the picture.
    fn middles(picture: &[u8]) -> [Option<f64>; 2] {
        let (w, scale) = (SIZE[0] as usize, f64::from(SIZE[1]) * 0.5 / (FOV.to_radians() * 0.5).tan());
        let mut sums = [(0.0, 0usize); 2];
        for (i, px) in picture.chunks_exact(4).enumerate() {
            if px[..3].iter().any(|c| *c > 24) {
                let x = i % w;
                let half = &mut sums[usize::from(x >= w / 2)];
                *half = (half.0 + x as f64 + 0.5, half.1 + 1);
            }
        }
        sums.map(|(sum, n)| (n > 20).then(|| (w as f64 * 0.5 - sum / n as f64) * DISTANCE / scale))
    }

    fn pose(entity: Id, origin: DVec3, sequence: Option<&str>, cycle: f32) -> ActorPose {
        let sequence = sequence.map(str::to_owned);
        ActorPose { entity, origin, angles: DVec3::ZERO, sequence, cycle, visible: true }
    }

    fn near(got: Option<f64>, y: f64) -> bool {
        got.is_some_and(|g| (g - y).abs() < 4.0)
    }

    #[test]
    fn two_actors_of_one_model_show_their_own_cycle_and_leave_nothing_behind() {
        let Some((device, queue)) = crate::test_gpu::gpu() else { return };
        let mut r = Renderer::new(&device, &queue);
        let mut am = assets("posed_actors");
        let mut doc = Document::default();
        let model = [("model".to_owned(), "models/test/walker.mdl".to_owned())];
        let (left, right) = (DVec3::new(0.0, 90.0, 0.0), DVec3::new(0.0, -120.0, 0.0));
        let a = doc.create_point_entity("prop_dynamic", left, &model).expect("create");
        let b = doc.create_point_entity("prop_dynamic", right, &model).expect("create");
        let mut play = ScenePlay::default();
        sync(&mut am, &mut doc, &mut r, &play, false);
        let map = shot(&mut r);
        assert!(near(middles(&map)[0], 90.0) && near(middles(&map)[1], -120.0), "{:?}", middles(&map));
        assert!(am.play_transforms.is_empty());

        // The arm of the walk goes 4 units a frame to +y, 10 frames a cycle.
        play.set(vec![pose(a, left, Some("walk_all"), 0.25), pose(b, right, Some("Walk_All"), 0.75)]);
        sync(&mut am, &mut doc, &mut r, &play, false);
        let m = middles(&shot(&mut r));
        assert!(near(m[0], 100.0) && near(m[1], -90.0), "each at its own cycle: {m:?}");
        let ids = am.poses.models.clone();
        assert!(ids.len() == 2 && ids[&a] != ids[&b]);

        for step in 0..12 {
            let cycle = step as f32 / 12.0;
            play.set(vec![
                pose(a, left + DVec3::Y * f64::from(step), Some("walk_all"), cycle),
                pose(b, right, Some("walk_all"), 0.75),
            ]);
            am.set_scene_poses_impl(&play);
            am.sync_scene_impl(&mut doc, &mut r, &opts(false));
            let m = middles(&shot(&mut r));
            let y = 90.0 + f64::from(step) + 40.0 * f64::from(cycle);
            assert!(near(m[0], y) && near(m[1], -90.0), "step {step}, the same frame: {m:?} and not {y}");
        }
        assert_eq!(am.poses.models, ids, "a new cycle makes no new model");

        let mut gone = pose(b, right, Some("walk_all"), 0.75);
        gone.visible = false;
        play.set(vec![pose(a, left, Some("run_all"), 0.5), gone]);
        sync(&mut am, &mut doc, &mut r, &play, false);
        let m = middles(&shot(&mut r));
        assert!(near(m[0], 110.0) && m[1].is_none(), "the run of the included model, and b is not there: {m:?}");
        assert!(!r.has_model(ids[&a]) && !r.has_model(ids[&b]), "the old models are gone");
        let run = am.poses.models[&a];

        play.set(vec![pose(a, left, Some("no_such_sequence"), 0.5), pose(b, right + DVec3::Y * 30.0, None, 0.0)]);
        sync(&mut am, &mut doc, &mut r, &play, false);
        let m = middles(&shot(&mut r));
        assert!(near(m[0], 90.0) && near(m[1], -90.0), "their own idle, at the pose: {m:?}");
        assert!(am.poses.models.is_empty() && !r.has_model(run));

        play.set(Vec::new());
        sync(&mut am, &mut doc, &mut r, &play, false);
        assert!(shot(&mut r) == map, "without poses the map is as it was");
        assert!(am.play_transforms.is_empty() && am.poses.hidden.is_empty());
    }

    #[test]
    fn lights_follow_their_pose() {
        let Some((device, queue)) = crate::test_gpu::gpu() else { return };
        let mut r = Renderer::new(&device, &queue);
        let mut am = assets("posed_lights");
        let mut doc = Document::default();
        let mut add = |class: &str, keys: &[(&str, &str)]| {
            let keys: Vec<(String, String)> = keys.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
            doc.create_point_entity(class, DVec3::new(0.0, 0.0, 100.0), &keys).expect("create")
        };
        let projector = add("env_projectedtexture", &[("target", "aim"), ("angles", "0 0 0")]);
        add("info_target", &[("targetname", "aim")]);
        let light = add("light", &[("_light", "255 255 255 300")]);
        let spot = add("point_spotlight", &[("spawnflags", "1"), ("SpotlightLength", "300")]);
        let mut play = ScenePlay::default();
        sync(&mut am, &mut doc, &mut r, &play, true);
        let counts = (r.projector_count(), r.light_count());
        assert_eq!(counts, (1, 2));

        let to = DVec3::new(500.0, 0.0, 40.0);
        let turned = |id| ActorPose { angles: DVec3::new(0.0, 90.0, 0.0), ..pose(id, to, None, 0.0) };
        play.set(vec![turned(projector), turned(light), turned(spot)]);
        sync(&mut am, &mut doc, &mut r, &play, true);
        assert_eq!((r.projector_count(), r.light_count()), counts);
        let p = crate::projectors::collect(&doc, None, &AHashMap::new(), &[], &am.poses.map);
        assert_eq!(p[0].pos, [500.0, 0.0, 40.0]);
        assert!((p[0].forward[1] - 1.0).abs() < 1e-5, "the pose aims it, not its target: {:?}", p[0].forward);
        let moved = am.play_transforms[&light].transform_point3(DVec3::new(0.0, 0.0, 100.0));
        assert!((moved - to).length() < 1e-9);
        let beam = am.scene.derived.beams().next().copied().expect("the beam of the spotlight");
        assert_eq!((beam.start, beam.end), ([500.0, 0.0, 40.0], [500.0, 300.0, 40.0]));
        assert!(am.poses.effect(beam.object).is_none(), "it is built at the pose, so it is not moved again");

        play.set(play.poses.iter().cloned().map(|p| ActorPose { visible: false, ..p }).collect());
        sync(&mut am, &mut doc, &mut r, &play, true);
        assert_eq!((r.projector_count(), r.light_count()), (0, 0), "none of them exists");
        play.set(Vec::new());
        sync(&mut am, &mut doc, &mut r, &play, true);
        assert_eq!((r.projector_count(), r.light_count()), counts);
    }

    #[test]
    fn a_shared_id_shows_the_copy_that_exists_and_trains_keep_their_transforms() {
        let mut doc = Document::default();
        let id = doc.create_point_entity("npc_test", DVec3::new(10.0, 0.0, 0.0), &[]).expect("create");
        let mut template = pose(id, DVec3::ZERO, None, 0.0);
        template.visible = false;
        let copy = pose(id, DVec3::new(50.0, 0.0, 0.0), Some(" walk "), f32::NAN);
        let map = by_entity(&doc, &[template, copy, pose(9999, DVec3::ZERO, None, 0.0)]);
        assert_eq!(map.len(), 1);
        assert!(map[&id].visible && map[&id].sequence.as_deref() == Some("walk") && map[&id].cycle == 0.0);
        assert_eq!(map[&id].delta.transform_point3(DVec3::new(10.0, 0.0, 0.0)), DVec3::new(50.0, 0.0, 0.0));

        let mut am = AssetManager::new(&hp_app::settings::Settings::default());
        let train = DMat4::from_translation(DVec3::X);
        am.poses.map = map;
        hp_app::AssetsApi::set_play_transforms(&mut am, &[(3, train), (id, train)]);
        assert_eq!(am.play_transforms[&3], train);
        assert_ne!(am.play_transforms[&id], train, "the pose wins");
        am.poses.map.clear();
        am.merge_play_transforms();
        assert_eq!(am.play_transforms[&id], train);
    }
}
