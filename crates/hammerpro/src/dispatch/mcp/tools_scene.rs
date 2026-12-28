//! CSEET Sequence Preview over MCP, the design side: the test player and the Scene timeline.

use hp_app::AppState;
use hp_app::runtime::TestPlayer;
use hp_mcp::protocol::ToolResult;
use hp_ui_viewports::io::timeline::{End, Lane, Timeline};
use hp_vmf::Id;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, R};
use crate::dispatch::scene_design::panel::{self, Who};

domain! { "scripted scenes";
    test_player: Editor, "Put the test player somewhere",
        "CSEET Sequence Preview: put a stand-in for the player on the floor of the editor views and get which \
        ai_script_conditions would fire with him there and why not (distance, view, line of sight), and which NPCs \
        see him. Without a selection every condition of the map is tested, else those that are selected or watch a \
        selected NPC. NPCs are where the map has them, or where the Scene timeline shows them at its playhead. In the \
        views he can be dragged by the disc at his feet, turned by the other one, and a click on the disc makes him \
        crouch. The map does not change.",
        {
            "feet": vec3("Where he stands. He is put on the floor below. Default: where he is now."),
            "yaw": number("Where he looks, in degrees. Default: at the nearest NPC.", -360.0, 360.0),
            "crouch": boolean("Crouched or standing."),
            "remove": boolean("Take him away."),
        }, [];
    scene_timeline: Editor, "Scene timeline",
        "CSEET Sequence Preview: the Scene timeline panel (View > Panels > Scene timeline). Simulates a scripted scene \
        in the background and shows a lane for each actor (walks, turns, animations, waits), light, sound and entity \
        that sends outputs; the 2D and 3D views show the actors and lights at the playhead. simulate runs the scene \
        now and waits for it. lanes returns the bars and marks: every bar says what decides its end. decides delay \
        or timer means one value of the map does: the delay of connection (index) of entity, which edit_connection \
        changes, or the RefireTime of the logic_timer entity. Everything else follows from walking distance, animation \
        length, a passing train or the player. warnings lists design mistakes: a script above or under the floor or without room, a \
        missing sequence, NPC or target, No Interruptions with an alarm, a light that turns too fast or points aside, \
        and several shadowed projected lights at once. To start where the player walks into a trigger use target \"#<entity id>\" and input \
        OnTrigger or OnStartTouch. For the raw samples of a scene see play_scene.",
        {
            "open": boolean("Show or hide the panel. Default: show."),
            "target": string("Name of the entity that starts the scene, or #<entity id> to fire one of its outputs. Empty: only the map start."),
            "input": string("Input, for example Trigger, or the output to fire."),
            "player": choice("Where the player is meanwhile.", &["nobody", "test_player", "recorded_walk"]),
            "seconds": number("How long to simulate.", 1.0, 180.0),
            "simulate": boolean("Simulate now."),
            "seek": number("Move the playhead to this second.", 0.0, 180.0),
            "play": boolean("Play or pause in the views."),
            "in_views": boolean("Show the moment of the playhead in the 2D and 3D views."),
            "auto": boolean("Simulate again after each change of the map."),
            "lanes": boolean("Return the lanes. Default: only after simulate."),
            "all": boolean("Also lanes and warnings of map logic that the start did not set off. Default false."),
            "lane": string("Only lanes whose name contains this."),
        }, [];
}

fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn test_player(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    if a.opt_bool("remove")?.unwrap_or(false) {
        let was = state.runtime.scene_design.player.take().is_some();
        return Ok(ToolResult::json(json!({ "removed": was })));
    }
    let old = state.runtime.scene_design.player;
    let feet = a.opt_vec3("feet")?;
    match (feet, old) {
        (Some(feet), _) => hp_ui_viewports::design::put_player(state, feet, None),
        (None, Some(_)) => {}
        (None, None) => return Err("feet is needed: there is no test player yet".into()),
    }
    let yaw = a.opt_f64("yaw", -360.0, 360.0)?;
    let crouch = a.opt_bool("crouch")?;
    if let Some(p) = &mut state.runtime.scene_design.player {
        *p = TestPlayer { yaw: yaw.unwrap_or(p.yaw), crouched: crouch.unwrap_or(p.crouched), ..*p };
    }
    // The views may not draw for a while: answer from here.
    let mut design = hp_ui_viewports::design::Design::default();
    design.update(state);
    let d = &state.runtime.scene_design;
    let p = d.player.unwrap_or_default();
    let conditions: Vec<Value> =
        d.verdicts.iter().map(|v| json!({"id": v.entity, "fires": v.passed, "why": v.text})).collect();
    let npcs: Vec<Value> = d
        .report
        .npcs
        .iter()
        .map(|n| json!({"id": n.id, "name": n.name, "sees_player": n.seen, "sight": n.sight, "sees_far": n.distance}))
        .collect();
    Ok(ToolResult::json(json!({
        "feet": p.feet.to_array().map(round), "yaw": round(p.yaw), "crouched": p.crouched,
        "conditions": conditions, "npcs": npcs, "notes": d.report.notes,
    })))
}

fn end_json(state: &AppState, end: &End) -> Value {
    let (decides, entity, connection): (&str, Option<Id>, Option<usize>) = match end {
        End::Delay(l) => ("delay", Some(l.entity), Some(l.connection)),
        End::Timer { entity, .. } => ("timer", Some(*entity), None),
        End::Walk => ("walking_distance", None, None),
        End::Turn => ("turning_speed", None, None),
        End::Animation => ("animation_length", None, None),
        End::Script(id) => ("script_end", Some(*id), None),
        End::Train(id) => ("train", Some(*id), None),
        End::Conditions(id) => ("conditions", Some(*id), None),
        End::Player => ("player", None, None),
        End::Start => ("simulation", None, None),
        End::Other => ("other", None, None),
    };
    let text = panel::end_text(state, end);
    json!({ "decides": decides, "entity": entity, "connection": connection, "text": text })
}

fn lane_json(state: &AppState, lane: &Lane) -> Value {
    let bars: Vec<Value> = lane
        .bars
        .iter()
        .map(|b| {
            json!({
                "from": round(b.from), "to": round(b.to), "kind": format!("{:?}", b.kind).to_lowercase(),
                "entity": b.entity, "label": b.label, "sequence": b.sequence, "end": end_json(state, &b.end),
            })
        })
        .collect();
    let marks: Vec<Value> = lane
        .marks
        .iter()
        .map(|m| {
            json!({
                "at": round(m.at), "kind": format!("{:?}", m.kind).to_lowercase(), "from": m.from, "to": m.to,
                "label": m.label, "connection": m.link.map(|l| l.connection),
                "delay": m.link.map(|l| round(l.delay)),
            })
        })
        .collect();
    json!({
        "kind": format!("{:?}", lane.kind).to_lowercase(), "entity": lane.entity, "name": lane.name, "bars": bars,
        "marks": marks, "sees_player": lane.seen.iter().map(|s| [round(s.0), round(s.1)]).collect::<Vec<_>>(),
    })
}

fn lanes_json(state: &AppState, t: &Timeline, wanted: &str, all: bool) -> Vec<Value> {
    let fits = |l: &&Lane| (all || !l.other) && (wanted.is_empty() || l.name.to_ascii_lowercase().contains(wanted));
    t.lanes.iter().filter(fits).map(|l| lane_json(state, l)).collect()
}

fn scene_timeline(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let on = a.opt_bool("open")?.unwrap_or(true);
    if state.runtime.scene_design.timeline_open != on {
        panel::open(state, Some(on));
    }
    let now = state.frame.time;
    let target = a.opt_str("target", 256)?.map(str::to_owned);
    let input = a.opt_str("input", 128)?.map(str::to_owned);
    let who = a.opt_enum("player", &["nobody", "test_player", "recorded_walk"])?;
    let seconds = a.opt_f64("seconds", 1.0, 180.0)?;
    let simulate = a.opt_bool("simulate")?.unwrap_or(false);
    let seek = a.opt_f64("seek", 0.0, 180.0)?;
    let play = a.opt_bool("play")?;
    let (shown, auto) = (a.opt_bool("in_views")?, a.opt_bool("auto")?);
    let lanes = a.opt_bool("lanes")?.unwrap_or(simulate);
    let all = a.opt_bool("all")?.unwrap_or(false);
    let wanted = a.opt_str("lane", 256)?.unwrap_or_default().to_ascii_lowercase();
    if let Some(who) = &who {
        let d = &state.runtime.scene_design;
        if who == "test_player" && d.player.is_none() {
            return Err("there is no test player: use test_player first".into());
        }
        if who == "recorded_walk" && d.walk.is_empty() {
            return Err("nothing was recorded: walk in the player view first".into());
        }
    }
    let result = panel::with(|p| {
        if let Some(target) = target {
            p.target = target;
        }
        if let Some(input) = input {
            p.input = input;
        }
        if let Some(who) = who.and_then(|w| Who::ALL.into_iter().find(|x| x.id() == w)) {
            p.who = who;
        }
        p.seconds = seconds.unwrap_or(p.seconds);
        p.shown = shown.unwrap_or(p.shown);
        p.auto = auto.unwrap_or(p.auto);
        let t = if simulate { Some(p.simulate_now(state)?) } else { p.timeline.clone() };
        if let Some(at) = seek {
            p.seek(now, at);
        }
        if let Some(play) = play {
            p.play(now, play);
        }
        Ok::<_, String>((t, p.playhead, p.target.clone(), p.input.clone(), p.who.id(), p.is_old(state)))
    });
    let (timeline, playhead, target, input, who, old) = result?;
    let lanes = timeline.as_ref().filter(|_| lanes).map(|t| lanes_json(state, t, &wanted, all));
    let notes: Vec<Value> = timeline
        .as_ref()
        .map(|t| t.notes.iter().map(|(at, text)| json!({"at": round(*at), "text": text})).collect())
        .unwrap_or_default();
    let warnings: Vec<Value> = timeline
        .as_ref()
        .map(|t| {
            let one = |w: &hp_ui_viewports::io::checks::Warning| {
                json!({"kind": format!("{:?}", w.kind), "entity": w.entity, "at": w.at.map(round), "text": panel::warning_text(w)})
            };
            t.warnings.iter().filter(|w| all || !w.other).map(one).collect()
        })
        .unwrap_or_default();
    Ok(ToolResult::json(json!({
        "open": on, "target": target, "input": input, "player": who, "playhead": round(playhead),
        "other_lanes": timeline.as_ref().map(|t| t.others), "seconds": timeline.as_ref().map(|t| round(t.seconds)), "map_changed_since": old, "lanes": lanes, "notes": notes,
        "warnings": warnings,
    })))
}

#[cfg(test)]
mod tests {
    use super::super::semantic_tests::{err, ok};
    use super::*;

    fn state() -> AppState {
        let mut s = hp_app::testing::test_state();
        let entity = |id: Id, class: &str, keys: &[(&str, &str)], outputs: &[(&str, &str)]| {
            let mut e = hp_vmf::Entity { id, classname: class.into(), ..Default::default() };
            for (k, v) in keys {
                e.set(k, *v);
            }
            e.connections = outputs.iter().map(|(o, v)| hp_vmf::Connection::parse(o, v)).collect();
            e
        };
        let any = ["ActorSeePlayer", "ActorSeeTarget", "PlayerActorLOS", "PlayerTargetLOS", "PlayerBlockingActor",
            "ActorInPVS", "ActorInVehicle", "PlayerInVehicle", "ScriptStatus"];
        let mut near: Vec<(&str, &str)> = any.iter().map(|k| (*k, "2")).collect();
        near.extend([("targetname", "near"), ("origin", "0 0 0"), ("Actor", "guard"), ("PlayerActorProximity", "300")]);
        near.extend([("PlayerActorFOV", "360"), ("PlayerTargetFOV", "360"), ("MinimumState", "1"), ("MaximumState", "3")]);
        let entities = vec![
            entity(2, "npc_combine_s", &[("targetname", "guard"), ("origin", "0 0 0")], &[]),
            entity(3, "ai_script_conditions", &near, &[]),
            entity(4, "logic_relay", &[("targetname", "go"), ("origin", "0 0 0")], &[("OnTrigger", "walk,BeginSequence,,1,-1")]),
            entity(5, "scripted_sequence", &[("targetname", "walk"), ("origin", "80 0 0"), ("m_iszEntity", "guard"), ("m_fMoveTo", "1")], &[]),
        ];
        s.doc = hp_editor::Document::from_map(hp_vmf::Map { entities, ..Default::default() });
        s
    }

    #[test]
    fn the_test_player_answers() {
        let _lang = hp_app::testing::lang_lock();
        let mut s = state();
        assert!(err(&mut s, "test_player", json!({})).contains("feet"));
        let r = ok(&mut s, "test_player", json!({"feet": [500, 0, 0]}));
        assert_eq!((r["conditions"][0]["fires"].as_bool(), r["yaw"].as_f64()), (Some(false), Some(180.0)), "{r}");
        let r = ok(&mut s, "test_player", json!({"feet": [200, 0, 0], "crouch": true}));
        assert_eq!((r["conditions"][0]["fires"].as_bool(), r["crouched"].as_bool()), (Some(true), Some(true)), "{r}");
        assert_eq!(r["npcs"][0]["sees_player"], true);
        assert_eq!(ok(&mut s, "test_player", json!({"remove": true}))["removed"], true);
    }

    #[test]
    fn the_timeline_answers() {
        let _lang = hp_app::testing::lang_lock();
        let mut s = state();
        let revision = s.doc.revision();
        assert!(err(&mut s, "scene_timeline", json!({"player": "test_player"})).contains("test_player"));
        let call = json!({"target": "go", "input": "Trigger", "player": "nobody", "seconds": 5, "simulate": true, "seek": 1.5});
        let r = ok(&mut s, "scene_timeline", call);
        let bars = &r["lanes"][0]["bars"];
        assert_eq!((bars[0]["kind"].as_str(), bars[1]["kind"].as_str()), (Some("free"), Some("walk")), "{r}");
        assert_eq!(bars[0]["end"]["decides"], "delay");
        assert_eq!((bars[0]["end"]["entity"].as_u64(), bars[0]["end"]["connection"].as_u64()), (Some(4), Some(0)));
        assert_eq!(bars[1]["end"]["decides"], "walking_distance");
        assert_eq!(r["playhead"], 1.5);
        let only = ok(&mut s, "scene_timeline", json!({"lanes": true, "lane": "GO"}));
        assert_eq!(only["lanes"].as_array().map(Vec::len), Some(1), "{only}");
        assert_eq!(s.doc.revision(), revision);
        assert_eq!(ok(&mut s, "scene_timeline", json!({"open": false}))["open"], false);
    }
}
