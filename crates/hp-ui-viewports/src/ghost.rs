//! CSEET Sequence Preview: the actor of the selected `scripted_sequence`, posed where the script has it.

use glam::DVec3;
use hp_app::state::PlayerModelPose;
use hp_app::{AppState, tf};
use hp_seq::actor::AnimSource;
use hp_seq::script::{MoveTo, ScriptDef, is_npc};
use hp_vmf::Entity;

fn model_of(state: &AppState, e: &Entity) -> Option<String> {
    let own = e.get("model").map(str::trim).filter(|m| !m.is_empty()).map(str::to_owned);
    own.or_else(|| state.assets.fgd()?.class(&e.classname)?.studio()?.model)
}

/// The NPC a script would take: by name, else by class.
fn actor<'a>(state: &'a AppState, wanted: &str) -> Option<&'a Entity> {
    let is = |v: &str| match wanted.strip_suffix('*') {
        Some(start) => v.get(..start.len()).is_some_and(|v| v.eq_ignore_ascii_case(start)),
        None => v.eq_ignore_ascii_case(wanted),
    };
    if wanted.is_empty() {
        return None;
    }
    let npcs = || state.doc.scene().entities().values().map(|n| &n.entity).filter(|e| is_npc(&e.classname));
    let named = npcs().filter(|e| e.get("targetname").is_some_and(|n| is(n.trim()))).min_by_key(|e| e.id);
    named.or_else(|| npcs().filter(|e| is(&e.classname)).min_by_key(|e| e.id))
}

/// The pose and what to say about it. `last`: as the action ends.
fn pose(anim: &dyn AnimSource, def: &ScriptDef, name: &str, model: String, last: bool) -> (PlayerModelPose, String) {
    let shown = [&def.play, &def.pre_idle, &def.post_idle].into_iter().find(|s| !s.is_empty()).cloned();
    let clip = shown.as_deref().and_then(|s| anim.clip(&model, s));
    let mut feet = def.origin;
    let mut yaw = def.yaw;
    let mut time = 0.0;
    let (sequence, text) = match (shown, clip) {
        (Some(s), Some(clip)) => {
            if last {
                // Just before the end: a looping sequence would show its first frame again.
                time = (clip.seconds - 0.01).max(0.0);
                if let Some((_, way, turn)) = clip.movement.last() {
                    let (sin, cos) = def.yaw.to_radians().sin_cos();
                    feet += DVec3::new(way.x * cos - way.y * sin, way.x * sin + way.y * cos, way.z);
                    yaw += turn;
                }
            }
            let text = if last {
                tf!("viewport.design.ghost_last", name, s)
            } else {
                tf!("viewport.design.ghost_first", name, s)
            };
            (s, text)
        }
        (missing, _) => {
            let idle = anim.idle(&model).unwrap_or_default();
            let text = match missing {
                Some(s) => tf!("viewport.design.ghost_unknown", name, s),
                None => tf!("viewport.design.ghost_stands", name),
            };
            (idle, text)
        }
    };
    (PlayerModelPose { model, feet, yaw, sequence, move_x: 0.0, move_y: 0.0, time }, text)
}

/// Shows the ghost of the selection, or takes it away. `was`: one is shown now.
pub fn update(state: &mut AppState, was: bool) -> bool {
    let found = wanted(state);
    let there = found.is_some();
    if there || was {
        let (pose, text) = found.unzip();
        let at = pose.as_ref().map(|p| p.feet);
        state.runtime.scene_design.ghost = at.zip(text);
        state.assets.set_player_model(pose);
    }
    there
}

fn wanted(state: &AppState) -> Option<(PlayerModelPose, String)> {
    if !state.settings.overlays.script_ghost || !state.settings.view.show_models {
        return None;
    }
    let ids = state.doc.selected_entity_ids();
    let scene = state.doc.scene();
    let scripts = ids.iter().filter_map(|id| scene.entity(*id)).map(|n| &n.entity);
    let script = scripts.into_iter().find(|e| e.classname.eq_ignore_ascii_case("scripted_sequence"))?;
    let origin = script.origin().filter(|o| o.is_finite())?;
    let yaw = script.angles().filter(|a| a.is_finite()).unwrap_or_default().y;
    let mut def = ScriptDef::read(script.id, origin, yaw, |k| script.get(k));
    let npc = actor(state, &def.entity)?;
    // The script plays where the NPC stands.
    if matches!(def.move_to, MoveTo::Wait | MoveTo::Face) {
        let posed = state.scene_play.pose(npc.id).filter(|p| p.visible && state.runtime.scene_design.frame.is_some());
        match posed {
            // The timeline shows him there already.
            Some(_) => return None,
            None => {
                // A script without a move is usually put where the one before ends, so its own place says most.
                def.move_to = MoveTo::Teleport;
            }
        }
    }
    let model = model_of(state, npc)?;
    let anim = state.assets.anim_source()?;
    let name = npc.get("targetname").map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&npc.classname).to_owned();
    Some(pose(&*anim, &def, &name, model, state.settings.overlays.script_ghost_last))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hp_seq::actor::{ClipInfo, Gait};

    struct Bow;

    impl AnimSource for Bow {
        fn clip(&self, _: &str, sequence: &str) -> Option<ClipInfo> {
            let movement = vec![(1.0, DVec3::X * 10.0, 90.0)];
            (sequence == "bow").then(|| ClipInfo { seconds: 2.0, looping: false, movement })
        }
        fn gait(&self, _: &str, _: bool) -> Option<Gait> {
            None
        }
        fn idle(&self, _: &str) -> Option<String> {
            Some("idle".into())
        }
        fn attachment(&self, _: &str, _: &str, _: f32, _: &str) -> Option<glam::DMat4> {
            None
        }
    }

    #[test]
    fn first_and_last_frame_of_the_action() {
        let mut def = ScriptDef { play: "bow".into(), yaw: 90.0, ..Default::default() };
        let (first, _) = pose(&Bow, &def, "guard", "m".into(), false);
        assert_eq!((first.sequence.as_str(), first.time, first.feet, first.yaw), ("bow", 0.0, DVec3::ZERO, 90.0));
        let (last, _) = pose(&Bow, &def, "guard", "m".into(), true);
        assert!((last.time - 1.99).abs() < 1e-3 && last.feet.distance(DVec3::Y * 10.0) < 1e-9 && last.yaw == 180.0);
        def.play = "dance".into();
        assert_eq!(pose(&Bow, &def, "guard", "m".into(), true).0.sequence, "idle", "a missing sequence is not shown");
    }

    #[test]
    fn the_actor_is_found_by_name_then_class() {
        let mut state = hp_app::testing::test_state();
        let npc = |id, name: &str| {
            let mut e = Entity { id, classname: "npc_citizen".into(), ..Default::default() };
            e.set("targetname", name);
            e
        };
        let entities = vec![npc(2, "bob"), npc(3, "al_1")];
        state.doc = hp_editor::Document::from_map(hp_vmf::Map { entities, ..Default::default() });
        let id = |w: &str| actor(&state, w).map(|e| e.id);
        assert_eq!((id("al_*"), id("npc_citizen"), id("eve"), id("")), (Some(3), Some(2), None, None));
    }
}
