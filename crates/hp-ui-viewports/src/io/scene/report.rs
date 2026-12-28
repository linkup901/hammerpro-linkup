//! What the player view and the replays say about a scene.

use hp_app::runtime::{SceneNpc, SceneReport, SceneRing};
use hp_app::{AppState, t, tf};
use hp_seq::script::{Mind, MoveTo, Phase};
use hp_seq::sight::{Condition, Detail, Evaluation, Look, LookReason, ScriptConditions, SightRules};
use hp_vmf::Id;

use super::{Now, Play, Spot};
use crate::io::surroundings::GraphState;

/// The keyvalues of an `ai_script_conditions` that are distances.
pub const PLAYER_ACTOR: &str = "PlayerActorProximity";
pub const PLAYER_TARGET: &str = "PlayerTargetProximity";
pub const ACTOR_TARGET: &str = "ActorTargetProximity";

/// One of these distances. 0: not tested, negative: farther than.
pub fn distance(c: &ScriptConditions, key: &str) -> f64 {
    match key {
        PLAYER_ACTOR => c.player_actor_proximity,
        PLAYER_TARGET => c.player_target_proximity,
        ACTOR_TARGET => c.actor_target_proximity,
        _ => 0.0,
    }
}

pub fn set_distance(c: &mut ScriptConditions, key: &str, value: f64) {
    match key {
        PLAYER_ACTOR => c.player_actor_proximity = value,
        PLAYER_TARGET => c.player_target_proximity = value,
        ACTOR_TARGET => c.actor_target_proximity = value,
        _ => {}
    }
}

/// Degrees per second above which a light jerks rather than turns.
pub const LIGHT_FAST: f64 = 120.0;
/// Degrees from the facing of its carrier above which a light looks misplaced.
pub const LIGHT_ASIDE: f64 = 45.0;

fn n(v: f64) -> String {
    format!("{v:.0}")
}

/// "a wall (brush 12)", "door_left"...
fn thing(state: &AppState, object: Option<Id>) -> String {
    let scene = state.doc.scene();
    let label = |id: Id| scene.entity(id).map_or_else(|| format!("#{id}"), |n| super::label(&n.entity));
    let Some(id) = object else { return t!("viewport.scene.a_door").to_owned() };
    match scene.solid(id).map(|s| s.owner) {
        Some(hp_editor::Owner::Entity(e)) => label(e),
        Some(hp_editor::Owner::World) => tf!("viewport.scene.a_wall", id),
        None => label(id),
    }
}

/// The same for something that may be invisible, like a clip brush.
pub fn thing_or(state: &AppState, object: Option<Id>) -> String {
    if object.is_none() { t!("viewport.scene.a_solid").to_owned() } else { thing(state, object) }
}

pub fn sight_text(state: &AppState, look: &Look, rules: &SightRules) -> String {
    match &look.reason {
        LookReason::Seen => tf!("viewport.scene.seen", n(look.distance)),
        LookReason::NotLooking(_) => t!("viewport.scene.not_looking").to_owned(),
        LookReason::TooFar { distance } => tf!("viewport.scene.too_far", n(*distance), n(rules.distance)),
        LookReason::TooHigh { height } => tf!("viewport.scene.too_high", n(*height)),
        LookReason::OutsideCone { angle } => {
            tf!("viewport.scene.outside", n(*angle), n(rules.cone_half_angle()))
        }
        LookReason::Blocked(b) => tf!("viewport.scene.blocked", thing(state, b.object)),
    }
}

/// Why an `ai_script_conditions` does not fire yet.
pub fn condition_text(state: &AppState, condition: Condition, detail: &Detail) -> String {
    match detail {
        Detail::Distance { distance, limit, .. } => tf!("viewport.scene.cond_distance", n(*distance), n(*limit)),
        Detail::Sees { look, .. } if !look.seen => t!("viewport.scene.cond_unseen").to_owned(),
        Detail::Line { blocker, .. } | Detail::SeesTarget { blocker, .. } => match blocker {
            Some(b) => tf!("viewport.scene.blocked", thing(state, b.object)),
            None => t!("viewport.scene.cond_clear").to_owned(),
        },
        Detail::Angle { angle, limit, .. } => tf!("viewport.scene.outside", n(*angle), n(*limit)),
        Detail::State { .. } => t!("viewport.scene.cond_state").to_owned(),
        _ => format!("{condition:?}"),
    }
}

/// The first condition that is still missing, or that all are met. Empty before the first test.
pub fn missing_text(state: &AppState, result: Option<&Evaluation>) -> String {
    match result.map(|r| r.failed().next()) {
        Some(Some(f)) => condition_text(state, f.condition, &f.detail),
        Some(None) => t!("viewport.scene.cond_met").to_owned(),
        None => String::new(),
    }
}

/// What an actor does: one word for the MCP, and a text in the language of the user for the view.
pub fn doing(now: &Now<'_>, play: &Play, id: Id) -> (&'static str, String) {
    let Some(a) = play.stage.actors.get(&id) else { return ("gone", String::new()) };
    let script = play.stage.held_by(id);
    let name = script.map(|s| now.label(s.id)).unwrap_or_default();
    match (a.mind, a.phase) {
        (Mind::Dead, _) => ("dead", t!("viewport.scene.dead").to_owned()),
        (Mind::Attack, _) => ("attacks", t!("viewport.scene.attacks").to_owned()),
        (Mind::Ai, _) => ("ai", t!("viewport.scene.free").to_owned()),
        (Mind::Script, Phase::Moving) if script.is_some_and(|s| s.move_to == MoveTo::Run) => {
            ("runs", tf!("viewport.scene.runs", name))
        }
        (Mind::Script, Phase::Moving) => ("walks", tf!("viewport.scene.walks", name)),
        (Mind::Script, Phase::Facing) => ("turns", tf!("viewport.scene.turns", name)),
        (Mind::Script, Phase::Ready | Phase::None) => ("waits", tf!("viewport.scene.waits", name)),
        (Mind::Script, Phase::Waiting) => ("waits_for_group", tf!("viewport.scene.waits_group", name)),
        (Mind::Script, Phase::Playing) => ("plays", tf!("viewport.scene.plays", name)),
        (Mind::Script, Phase::PostIdle) => ("post_idle", tf!("viewport.scene.plays", name)),
    }
}

impl Play {
    pub fn report(&self, now: &Now<'_>) -> SceneReport {
        let mut out = SceneReport { camera: self.camera.as_ref().map(|c| now.label(c.id)), ..Default::default() };
        if now.around.graph_state == GraphState::Old && !self.eyes.is_empty() {
            out.notes.push(t!("viewport.scene.old_graph").to_owned());
        }
        for (id, eyes) in &self.eyes {
            let Some(a) = self.stage.actors.get(id).filter(|a| a.present && a.mind != Mind::Dead) else { continue };
            let look = eyes.look.as_ref();
            let seen = look.is_some_and(|l| l.seen);
            let mut sight = look.map(|l| sight_text(now.state, l, &eyes.rules)).unwrap_or_default();
            if seen && a.mind == Mind::Script {
                sight = format!("{sight} - {}", t!("viewport.scene.script_first"));
            } else if seen && !eyes.hostile && !a.enemy {
                sight = format!("{sight} - {}", t!("viewport.scene.friend"));
            }
            let forward = self.gaze(now, a);
            let beam = self.beams.values().find(|b| b.actor == *id);
            let light = beam.map(|b| {
                let side = if b.off >= 0.0 { t!("viewport.scene.left") } else { t!("viewport.scene.right") };
                tf!("viewport.scene.light", n(b.speed), n(b.fastest), n(b.off.abs()), side)
            });
            out.npcs.push(SceneNpc {
                id: *id,
                name: now.label(*id),
                doing: doing(now, self, *id).1,
                sight,
                seen,
                light: light.unwrap_or_default(),
                light_wrong: beam.is_some_and(|b| b.fastest > LIGHT_FAST || b.off.abs() > LIGHT_ASIDE),
                attacks: a.mind == Mind::Attack,
                origin: a.origin,
                eye: a.origin + eyes.rules.eye_offset,
                yaw: forward.y.atan2(forward.x).to_degrees(),
                half_angle: eyes.rules.cone_half_angle(),
                distance: eyes.rules.distance,
                blocked: look.and_then(|l| match &l.reason {
                    LookReason::Blocked(b) => Some(b.point),
                    _ => None,
                }),
                ahead: a.ahead(),
                guess: !a.route.from_graph,
                quiet: false,
            });
        }
        for (id, w) in &self.watchers {
            if !w.enabled {
                continue;
            }
            let c = &w.conditions;
            let why = missing_text(now.state, w.last.as_ref());
            let passes = |wanted: Condition| {
                w.last.as_ref().is_some_and(|l| l.checks.iter().any(|c| c.condition == wanted && c.passed))
            };
            let mut ring = |center: Option<glam::DVec3>, key: &'static str, wanted: Condition| {
                let limit = distance(c, key);
                if let Some(center) = center.filter(|_| limit != 0.0) {
                    let text = format!("{} {}: {why}", now.label(*id), n(limit.abs()));
                    let passed = passes(wanted);
                    let radius = limit.abs();
                    out.rings.push(SceneRing { center, radius, passed, text, entity: *id, key, value: limit });
                }
            };
            for (actor, _) in &w.runs {
                let at = actor.and_then(|a| self.stage.actors.get(&a)).map(|a| a.origin);
                ring(at, PLAYER_ACTOR, Condition::PlayerActorProximity);
            }
            let target = now.find(&c.target).and_then(|t| self.spot_matrix(now, Spot::Entity(t), false));
            let target = target.map(|m| m.w_axis.truncate());
            ring(target, PLAYER_TARGET, Condition::PlayerTargetProximity);
            ring(target, ACTOR_TARGET, Condition::ActorTargetProximity);
            let quiet = [c.player_actor_proximity, c.player_target_proximity, c.actor_target_proximity];
            if quiet.iter().all(|d| *d == 0.0) {
                out.notes.push(format!("{}: {why}", now.label(*id)));
            }
        }
        out
    }
}