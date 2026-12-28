//! CSEET Sequence Preview: joins the scripted scene to the I/O simulation.

use std::collections::HashSet;

use glam::DVec3;
use hp_app::AppState;
use hp_app::runtime::SceneReport;
use hp_seq::actor::ActorPose;
use hp_scenephys::Death;
use hp_seq::script::{Mind, is_npc};
use hp_vmf::{Entity, Id};

use super::scene::{Did, Now, Play};
use super::{IoSim, class, key_true, toggles_visibility};
use crate::player::{self, Doors};

/// Seconds until the game removes a dead NPC.
const REMOVED_AFTER: f64 = 2.0;

/// Inputs that start a scene on a map that had none.
fn opens_a_scene(input: &str, class: &str) -> bool {
    input.starts_with("setparent")
        || (class == "env_projectedtexture" && input == "target")
        || (class.starts_with("prop_dynamic") && matches!(input, "setanimation" | "setdefaultanimation"))
        || (is_npc(class) && input == "updateenemymemory")
}

impl IoSim {
    fn now<'a>(&'a self, state: &'a AppState, doors: &'a Doors, feet: DVec3) -> Now<'a> {
        Now {
            state,
            around: &self.around,
            doors,
            hidden: &self.hidden,
            gone: &self.gone,
            lights: &self.projectors,
            physics: &self.physics,
            moved: &self.frames,
            feet,
            crouched: self.crouched,
            look: self.looking,
        }
    }

    pub(super) fn open_scene(&mut self, state: &AppState) {
        self.around.connect(state);
        let doors = Doors::default();
        let Some(mut play) = Play::new(&self.now(state, &doors, DVec3::ZERO)) else { return };
        for id in play.waiting() {
            self.gone.insert(*id);
            self.hidden.insert(*id);
            self.timers.remove(id);
        }
        play.begin(&self.now(state, &doors, DVec3::ZERO));
        self.scene = Some(Box::new(play));
        self.absorb(state);
    }

    /// Keeps what a scene needs of the content system up to date. Nothing to do without a scene.
    pub fn refresh(
        &mut self,
        state: &mut AppState,
        doors: &Doors,
        trains: &crate::trains::Trains,
        feet: DVec3,
        dt: f64,
    ) {
        if let Some(scene) = &self.scene {
            self.around.refresh(state, doors, trains, &self.hidden, &scene.centers(feet), dt);
        }
    }

    /// Where the player looks (pitch and yaw).
    pub fn set_look(&mut self, pitch: f64, yaw: f64) {
        self.looking = (pitch, yaw);
    }

    pub(super) fn step_scene(&mut self, state: &AppState, doors: &Doors, feet: DVec3, height: f64, dt: f64) {
        self.crouched = height < player::HEIGHT;
        self.remove_dead();
        let Some(mut scene) = self.scene.take() else { return };
        scene.step(&self.now(state, doors, feet), dt);
        if scene.view().is_none() {
            self.view_left = None;
        }
        self.scene = Some(scene);
        self.absorb(state);
    }

    fn absorb(&mut self, state: &AppState) {
        let Some(did) = self.scene.as_mut().map(|s| s.take_did()) else { return };
        for did in did {
            match did {
                Did::Output(id, output) => self.fire(state, id, output),
                Did::Note(text) => {
                    if let Some(trace) = &mut self.trace {
                        trace.record(self.time, "note", None, None, &text, "", "");
                    }
                    self.note(text);
                }
                Did::Sight { npc, seen, text } => {
                    if let Some(trace) = &mut self.trace {
                        trace.record(self.time, if seen { "seen" } else { "unseen" }, Some(npc), None, &text, "", "");
                    }
                    let name = state.doc.scene().entity(npc).map(|n| super::label(&n.entity)).unwrap_or_default();
                    self.note(hp_app::tf!("viewport.scene.sees", name, text));
                }
            }
        }
    }

    /// An NPC is killed: it falls, and what hangs on it stays in the air until the game removes it.
    fn die(&mut self, state: &AppState, doors: &Doors, id: Id) {
        let mut death = Death::default();
        if let Some(a) = self.scene.as_ref().and_then(|s| s.stage.actors.get(&id)) {
            if a.mind == Mind::Dead {
                return;
            }
            death.placement = Some(glam::DMat4::from_rotation_translation(hp_geom::angles_to_quat(a.angles), a.origin));
            death.sequence = a.sequence.clone().map(|s| (s, a.cycle));
            if a.moving() {
                let running = a.mind == Mind::Attack;
                let speed = self.around.anim.gait(&a.model, running).map_or(0.0, |g| g.speed);
                let (sin, cos) = a.angles.y.to_radians().sin_cos();
                death.velocity = DVec3::new(cos, sin, 0.0) * speed;
            }
        }
        self.fire(state, id, "OnDeath");
        self.kill(state, doors, id, &death);
        if let Some(scene) = &mut self.scene {
            scene.stage.kill(id);
        }
        self.dying.push((self.time + REMOVED_AFTER, id));
        self.absorb(state);
    }

    /// `BecomeRagdollOnClient`: the dead are removed two seconds later, with everything parented to them.
    fn remove_dead(&mut self) {
        let time = self.time;
        let due: Vec<Id> = self.dying.iter().filter(|d| d.0 <= time).map(|d| d.1).collect();
        if due.is_empty() {
            return;
        }
        self.dying.retain(|d| d.0 > time);
        for id in due {
            for member in self.scene.as_ref().map(|s| s.family(id)).unwrap_or_default() {
                if member == id {
                    // Its ragdoll stays.
                    self.gone.insert(id);
                } else {
                    self.vanish(member);
                }
            }
        }
    }

    fn vanish(&mut self, id: Id) {
        self.gone.insert(id);
        self.hidden.insert(id);
        self.disabled.insert(id);
        self.timers.remove(&id);
        if let Some(scene) = &mut self.scene {
            scene.kill(id);
        }
    }

    /// Inputs that the scene handles. False: the others have to.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn scene_input(
        &mut self,
        state: &AppState,
        doors: &Doors,
        id: Id,
        e: &Entity,
        input: &str,
        param: &str,
        feet: DVec3,
    ) -> bool {
        let c = class(e);
        if self.scene.is_none() && opens_a_scene(input, &c) {
            self.scene = Some(Box::default());
        }
        let Some(mut scene) = self.scene.take() else { return false };
        let dies = is_npc(&c) && input == "sethealth" && param.trim().parse::<f64>().is_ok_and(|v| v <= 0.0);
        let spawns = match c.as_str() {
            "point_template" => input == "forcespawn",
            "env_entity_maker" => input.starts_with("forcespawn"),
            _ => false,
        };
        if dies {
            self.scene = Some(scene);
            self.die(state, doors, id);
            return true;
        }
        if matches!(input, "kill" | "killhierarchy" | "break") {
            let family = scene.family(id);
            self.scene = Some(scene);
            for member in family {
                self.vanish(member);
            }
            self.absorb(state);
            // The general "Kill" does the rest.
            return false;
        }
        if spawns {
            let handled = self.spawn(state, doors, &mut scene, id, e, input, param, feet);
            self.scene = Some(scene);
            self.absorb(state);
            return handled;
        }
        let handled = scene.input(&self.now(state, doors, feet), id, input, param);
        self.scene = Some(scene);
        self.absorb(state);
        handled
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn(
        &mut self,
        state: &AppState,
        doors: &Doors,
        scene: &mut Play,
        id: Id,
        e: &Entity,
        input: &str,
        param: &str,
        feet: DVec3,
    ) -> bool {
        let maker = !e.classname.eq_ignore_ascii_case("point_template");
        let entities = state.doc.scene().entities();
        let named = |name: &str| {
            let name = name.trim();
            let mut all: Vec<Id> = entities
                .values()
                .filter(|n| !name.is_empty() && !self.gone.contains(&n.entity.id))
                .filter(|n| n.entity.get("targetname").is_some_and(|t| t.trim().eq_ignore_ascii_case(name)))
                .map(|n| n.entity.id)
                .collect();
            all.sort_unstable();
            all.into_iter()
        };
        let is_template = |t: &Id| !scene.members(*t).is_empty();
        let template =
            if maker { named(e.get("EntityTemplate").unwrap_or_default()).find(is_template) } else { Some(id) };
        let Some(template) = template else { return false };
        let place = if input == "forcespawnatentityorigin" { named(param).next() } else { maker.then_some(id) };
        if input == "forcespawnatentityorigin" && place.is_none() {
            return true;
        }
        let place = place.map(|p| scene.place_of(&self.now(state, doors, feet), p));
        for member in scene.members(template) {
            let Some(e) = state.doc.scene().entity(*member).map(|n| &n.entity) else { continue };
            self.gone.remove(member);
            self.hidden.remove(member);
            self.disabled.remove(member);
            self.inside.remove(member);
            self.left.retain(|(id, _), _| id != member);
            if key_true(e, "StartDisabled") {
                self.disabled.insert(*member);
                if toggles_visibility(&class(e)) {
                    self.hidden.insert(*member);
                }
            }
            self.reset_timer(*member);
        }
        scene.spawn(&self.now(state, doors, feet), template, place);
        self.scene_said(state, scene);
        let from = state.doc.scene().entity(template).map(|n| super::scene::home(&n.entity)).unwrap_or_default();
        let delta = place.map_or(glam::DMat4::IDENTITY, |p| p * from.inverse());
        let members = scene.members(template).to_vec();
        self.physics_spawn(state, maker.then_some(e), &members, delta);
        self.fire(state, id, "OnEntitySpawned");
        true
    }

    /// The outputs of what just spawned come before `OnEntitySpawned`.
    fn scene_said(&mut self, state: &AppState, scene: &mut Play) {
        let taken = std::mem::take(scene);
        self.scene = Some(Box::new(taken));
        self.absorb(state);
        if let Some(back) = self.scene.take() {
            *scene = *back;
        }
    }

    pub fn tune(&mut self, id: Id, key: &'static str, value: f64) {
        if let Some(scene) = &mut self.scene {
            scene.tune(id, key, value);
        }
    }

    pub fn has_scene(&self) -> bool {
        self.scene.is_some()
    }

    /// What the scene and its physics changed, for the renderer.
    pub fn scene_poses(&self, state: &AppState, doors: &Doors, feet: DVec3) -> Vec<ActorPose> {
        let scene = self.scene.as_ref().map(|s| s.poses(&self.now(state, doors, feet))).unwrap_or_default();
        let physics = self.physics_poses(state);
        if physics.is_empty() {
            return scene;
        }
        let mut all: std::collections::BTreeMap<Id, ActorPose> = scene.into_iter().map(|p| (p.entity, p)).collect();
        // The physics also names template entities it did not spawn itself; those are the scene's.
        let absent = |id: &Id| self.gone.contains(id) || self.hidden.contains(id);
        all.extend(physics.into_iter().filter(|p| p.visible || absent(&p.entity)).map(|p| (p.entity, p)));
        all.into_values().collect()
    }

    pub fn scene_report(&self, state: &AppState, doors: &Doors, feet: DVec3) -> SceneReport {
        let Some(scene) = &self.scene else { return SceneReport::default() };
        let mut report = scene.report(&self.now(state, doors, feet));
        if self.scene_view().is_none() {
            report.camera = None;
        }
        report
    }

    /// The scene, with the moment it is in.
    pub fn with_scene<R>(
        &self,
        state: &AppState,
        doors: &Doors,
        feet: DVec3,
        f: impl FnOnce(&Play, &Now<'_>) -> R,
    ) -> Option<R> {
        self.scene.as_ref().map(|s| f(s, &self.now(state, doors, feet)))
    }

    /// The scene camera the player looks through: place, pitch yaw roll, and whether he is held still.
    pub fn scene_view(&self) -> Option<(DVec3, DVec3, bool)> {
        let (id, origin, angles, held) = self.scene.as_ref()?.view()?;
        (self.view_left != Some(id)).then_some((origin, angles, held))
    }

    /// Back to the eyes of the player. The scene goes on. False without a scene camera.
    pub fn leave_scene_view(&mut self) -> bool {
        let id = self.scene.as_ref().and_then(|s| s.view()).map(|v| v.0);
        let left = id.is_some() && id != self.view_left;
        if left {
            self.view_left = id;
        }
        left
    }

    pub fn gone(&self) -> &HashSet<Id> {
        &self.gone
    }
}