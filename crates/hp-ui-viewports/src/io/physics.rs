//! CSEET: physics that starts at the right moment of a scene. The simulation itself is `hp_scenephys::LivePhysics`;
//! here the player view's logic feeds it.

use std::collections::HashMap;

use glam::DMat4;
use hp_app::{AppState, tf};
use hp_scenephys::{Death, LivePhysics, Map};
use hp_seq::actor::ActorPose;
use hp_vmf::{Entity, Id};

use super::IoSim;
use crate::player::Doors;

fn map(state: &AppState) -> Map<'_> {
    Map::new(&state.doc, state.assets.fs())
}

/// The model a class has when the entity does not name one.
fn class_model(state: &AppState, e: &Entity) -> Option<String> {
    state.assets.fgd()?.class(&e.classname)?.studio()?.model
}

impl IoSim {
    /// Answers the inputs of props, physboxes, explosions and makers. False: the input is for the rest of the logic.
    pub(super) fn physics_input(
        &mut self,
        state: &AppState,
        doors: &Doors,
        e: &Entity,
        class: &str,
        input: &str,
        param: &str,
    ) -> bool {
        let goes = matches!(input, "kill" | "killhierarchy" | "disable" | "toggle");
        if !goes && !hp_scenephys::live::accepts(class, input) {
            return false;
        }
        let moved = self.physics_moved(doors);
        if goes {
            self.physics.support_lost(map(state), e.id, &moved, &self.hidden);
            return false;
        }
        if input == "becomeragdoll" {
            return self.kill(state, doors, e.id, &Death::default());
        }
        let done = self.physics.input(map(state), e.id, input, param, &moved, &self.hidden);
        self.physics_results(state);
        done
    }

    /// An NPC dies: it falls as a ragdoll with the speed and the push of `death`. False when its model has none.
    pub fn kill(&mut self, state: &AppState, doors: &Doors, id: Id, death: &Death) -> bool {
        let Some(node) = state.doc.scene().entity(id) else { return false };
        let mut death = death.clone();
        death.model = death.model.or_else(|| class_model(state, &node.entity));
        if death.placement.is_none()
            && let Some(delta) = self.physics_moved(doors).get(&id)
        {
            death.placement = Some(*delta * hp_scenephys::build::matrix(hp_scenephys::build::placement(&node.entity)));
        }
        let done = self.physics.kill(map(state), id, &death);
        if done && let Some(scene) = &mut self.scene {
            scene.stage.kill(id);
        }
        self.physics_results(state);
        done
    }

    /// Moves the physics to the time of the logic.
    pub(super) fn physics_step(&mut self, state: &AppState, doors: &Doors, dt: f64) {
        if self.physics.started() {
            let moved = self.physics_moved(doors);
            self.physics.step(map(state), dt, &moved, &self.hidden);
            self.physics_results(state);
        }
    }

    pub fn physics(&self) -> &LivePhysics {
        &self.physics
    }

    /// Props, ragdolls and what is attached to them, where the physics has them.
    pub fn physics_poses(&self, state: &AppState) -> Vec<ActorPose> {
        self.physics.poses(map(state))
    }

    /// The same for brush entities, as transforms from their place in the map.
    pub fn physics_transforms(&self, state: &AppState) -> Vec<(Id, DMat4)> {
        self.physics.transforms(map(state))
    }

    /// What a template spawned that moves by physics, and the push a maker gives it.
    pub(super) fn physics_spawn(&mut self, state: &AppState, maker: Option<&Entity>, ids: &[Id], delta: DMat4) {
        let physical = |id: &Id| {
            let class = state.doc.scene().entity(*id).map(|n| n.entity.classname.to_ascii_lowercase());
            class.is_some_and(|c| hp_scenephys::live::is_physical(&c))
        };
        let ids: Vec<Id> = ids.iter().copied().filter(physical).collect();
        if ids.is_empty() {
            return;
        }
        let roots = self.physics.spawn(map(state), &ids, delta);
        if let Some(maker) = maker {
            self.physics.launch(map(state), maker, &roots);
        }
        self.physics_results(state);
    }

    fn physics_moved(&self, doors: &Doors) -> HashMap<Id, DMat4> {
        let mut moved = self.moved.clone();
        let carriers = self.physics.carriers().filter(|id| doors.moved(*id));
        moved.extend(carriers.map(|id| (id, doors.transform(id))));
        moved
    }

    fn physics_results(&mut self, state: &AppState) {
        for (id, visible) in self.physics.take_visibility() {
            if visible {
                self.hidden.remove(&id);
            } else {
                self.hidden.insert(id);
                self.disabled.insert(id);
                self.timers.remove(&id);
            }
        }
        for (id, output) in self.physics.take_outputs() {
            self.fire(state, id, output);
        }
        let report = self.physics.report();
        if report.skipped.len() != self.physics_noted.0 {
            self.physics_noted.0 = report.skipped.len();
            let model = report.skipped.last().cloned().unwrap_or_default();
            self.note(tf!("viewport.io.physics_no_model", model));
        }
        let left_out = self.physics.report().left_out;
        if left_out > 0 && !self.physics_noted.1 {
            self.physics_noted.1 = true;
            self.note(tf!("viewport.io.physics_left_out", left_out));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec3;
    use hp_editor::{Document, Owner};
    use hp_vmf::Connection;

    fn block(doc: &mut Document, min: [f64; 3], max: [f64; 3], owner: Owner) {
        let bounds = hp_geom::Aabb::new(min.into(), max.into());
        doc.create_primitive(&hp_geom::PrimitiveParams { bounds, ..Default::default() }, owner).unwrap();
    }

    #[test]
    fn the_logic_starts_physics_and_hears_from_it() {
        let mut state = hp_app::testing::test_state();
        state.doc = Document::new_empty();
        let doc = &mut state.doc;
        block(doc, [-512.0, -512.0, -32.0], [512.0, 512.0, 0.0], Owner::World);
        let mut point = |class: &str, keys: &[(&str, &str)], outputs: &[(&str, &str)]| {
            let keys: Vec<_> = keys.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            let id = doc.create_point_entity(class, DVec3::ZERO, &keys).unwrap();
            let outputs = outputs.iter().map(|(o, v)| Connection::parse(o, v)).collect();
            doc.edit_entity(id, |e| e.connections = outputs).unwrap();
            id
        };
        let relay = point("logic_relay", &[], &[("OnTrigger", "crate,EnableMotion,,0.5,-1")]);
        let freed = [("OnMotionEnabled", "count,Add,1,0,-1"), ("OnBreak", "count,Add,10,0,-1")];
        let physbox = point("func_physbox", &[("targetname", "crate"), ("spawnflags", "32768")], &freed);
        let lamp = point("light", &[("parentname", "crate"), ("targetname", "lamp")], &[]);
        let count = point("math_counter", &[("targetname", "count")], &[]);
        let end = point("logic_relay", &[], &[("OnTrigger", "crate,Break,,0,-1")]);
        block(doc, [0.0, 0.0, 100.0], [32.0, 32.0, 132.0], Owner::Entity(physbox));
        let revision = state.doc.revision();
        let mut sim = IoSim::new(&state);
        let mut doors = Doors::default();
        let mut run = |sim: &mut IoSim, seconds: f64| {
            for _ in 0..(seconds * 60.0) as usize {
                sim.step(&state, &mut doors, DVec3::new(0.0, 400.0, 0.0), 72.0, 1.0 / 60.0);
            }
        };
        run(&mut sim, 1.0);
        assert!(!sim.physics().started() && sim.physics_poses(&state).is_empty());
        sim.fire(&state, relay, "OnTrigger");
        run(&mut sim, 0.4);
        assert!(!sim.physics().started(), "not before its moment");
        run(&mut sim, 3.0);
        assert_eq!(sim.counters[&count], 1.0);
        let moved = sim.physics_transforms(&state);
        assert!(moved.len() == 1 && (moved[0].1.w_axis.z + 100.0).abs() < 1.0, "{moved:?}");
        let poses = sim.physics_poses(&state);
        assert!(poses.len() == 1 && poses[0].entity == lamp && (poses[0].origin.z + 100.0).abs() < 1.5, "{poses:?}");
        sim.fire(&state, end, "OnTrigger");
        run(&mut sim, 0.1);
        assert_eq!(sim.counters[&count], 11.0);
        assert!(sim.hidden().contains(&physbox) && sim.hidden().contains(&lamp));
        assert!(sim.physics_transforms(&state).is_empty());
        let fresh = IoSim::new(&state);
        assert!(!fresh.physics().started() && !fresh.hidden().contains(&physbox), "a new start knows nothing");
        assert_eq!(state.doc.revision(), revision);
    }
}
