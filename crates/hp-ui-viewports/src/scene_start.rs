//! CSEET Sequence Preview: starting and disturbing a scene in the player view: send the start input to what is
//! selected in the editor, and shoot at breakables and NPCs.

use glam::DVec3;
use hp_app::AppState;
use hp_vmf::Id;

use crate::player::{Collider, DocCollider};

const RANGE: f64 = 4096.0;

/// The input that sets an entity going, as a map maker would fire it.
pub fn start_input(class: &str) -> &'static str {
    let c = class.to_ascii_lowercase();
    match c.as_str() {
        "point_template" | "env_entity_maker" | "npc_template_maker" => "ForceSpawn",
        "scripted_sequence" => "BeginSequence",
        "logic_choreographed_scene" => "Start",
        "logic_timer" => "FireTimer",
        "ai_script_conditions" | "logic_measure_movement" | "point_viewcontrol" => "Enable",
        "func_button" | "func_rot_button" => "Press",
        "env_projectedtexture" => "TurnOn",
        "func_breakable" | "func_breakable_surf" => "Break",
        _ if c.starts_with("npc_") => "Interrupt",
        _ if c.starts_with("prop_") => "Break",
        _ => "Trigger",
    }
}

fn hit_box(from: DVec3, dir: DVec3, lo: DVec3, hi: DVec3) -> Option<f64> {
    let (mut near, mut far) = (0.0_f64, RANGE);
    for k in 0..3 {
        if dir[k].abs() < 1e-9 {
            if from[k] < lo[k] || from[k] > hi[k] {
                return None;
            }
            continue;
        }
        let (a, b) = ((lo[k] - from[k]) / dir[k], (hi[k] - from[k]) / dir[k]);
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    (near <= far).then_some(near)
}

/// The NPC or breakable under the crosshair, when nothing is in the way.
pub fn aimed(state: &AppState, hidden: &std::collections::HashSet<Id>, eye: DVec3, look: DVec3) -> Option<Id> {
    let scene = state.doc.scene();
    let dir = look.try_normalize()?;
    let class = |id: Id| scene.entity(id).map(|n| n.entity.classname.to_ascii_lowercase()).unwrap_or_default();
    let posed = &state.scene_play.poses;
    let actors = posed.iter().filter(|p| p.visible && class(p.entity).starts_with("npc_")).filter_map(|p| {
        let half = DVec3::new(16.0, 16.0, 0.0);
        hit_box(eye, dir, p.origin - half, p.origin + half + DVec3::Z * 72.0).map(|t| (t, p.entity))
    });
    let things = scene.entities().values().filter_map(|n| {
        let e = &n.entity;
        let c = e.classname.to_ascii_lowercase();
        let breaks = c.starts_with("func_breakable") || c.starts_with("prop_physics") || c == "func_physbox";
        if !breaks || hidden.contains(&e.id) || posed.iter().any(|p| p.entity == e.id) {
            return None;
        }
        let b = state.entity_bounds(e)?;
        hit_box(eye, dir, b.min, b.max).map(|t| (t, e.id))
    });
    let (t, id) = actors.chain(things).min_by(|a, b| a.0.total_cmp(&b.0))?;
    let world = DocCollider { state, props: None, except: Some(id), doors: None, hidden: Some(hidden), trains: None };
    world.trace(eye, dir, RANGE).is_none_or(|w| w >= t - 4.0).then_some(id)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn starts_and_boxes() {
        assert_eq!(start_input("logic_relay"), "Trigger");
        assert_eq!(start_input("Point_Template"), "ForceSpawn");
        assert_eq!(start_input("npc_combine_s"), "Interrupt");
        let (lo, hi) = (DVec3::new(100.0, -16.0, 0.0), DVec3::new(132.0, 16.0, 72.0));
        let eye = DVec3::new(0.0, 0.0, 64.0);
        assert!((hit_box(eye, DVec3::X, lo, hi).unwrap() - 100.0).abs() < 1e-9);
        assert_eq!(hit_box(eye, -DVec3::X, lo, hi), None);
        assert_eq!(hit_box(eye, DVec3::Y, lo, hi), None);
    }

    #[test]
    fn the_npc_in_front_is_aimed_at() {
        let mut state = hp_app::testing::test_state();
        let id = state.doc.scene().entities().keys().copied().next().unwrap();
        state.doc.set_entity_class(&[id], "npc_combine_s").unwrap();
        state.scene_play.set(vec![hp_seq::actor::ActorPose {
            entity: id,
            origin: DVec3::new(9200.0, 9000.0, 9000.0),
            angles: DVec3::ZERO,
            sequence: None,
            cycle: 0.0,
            visible: true,
        }]);
        let eye = DVec3::new(9000.0, 9000.0, 9064.0);
        let none = std::collections::HashSet::new();
        assert_eq!(aimed(&state, &none, eye, DVec3::X), Some(id));
        assert_eq!(aimed(&state, &none, eye, DVec3::Y), None);
    }
}