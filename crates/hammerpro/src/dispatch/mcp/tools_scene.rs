//! CSEET Sequence Preview over MCP, the design side: the test player and the Scene timeline.

use hp_app::AppState;
use hp_app::runtime::TestPlayer;
use hp_mcp::protocol::ToolResult;
use hp_ui_viewports::io::gamelog::{GameLog, Row, RowKind};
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
        several shadowed projected lights at once, and an NPC that walks through a closed door. Doors that move have a \
        lane of their own. The simulation starts from the map as it spawns: before plays earlier starts first, quickly, \
        so that doors they open are open; before_suggestions names those that open the doors in the way. log_file compares with the game: a console log of the same scene, \
        made with the launch option -condebug and developer 2 in the console (console.log in the mod folder). game then \
        lists what both did with the difference in seconds (above zero: the preview is later), biggest first, and what \
        only one of them did; times count from the start of the scene. To start where the player walks into a trigger use target \"#<entity id>\" and input \
        OnTrigger or OnStartTouch. For the raw samples of a scene see play_scene.",
        {
            "open": boolean("Show or hide the panel. Default: show."),
            "target": string("Name of the entity that starts the scene, or #<entity id> to fire one of its outputs. Empty: only the map start."),
            "input": string("Input, for example Trigger, or the output to fire."),
            "before": strings("Earlier starts to play first, in this order, as name.Input (cp_scan.Trigger) or #<entity id>.OnOutput; a name alone gets its usual input. Stays for this map; an empty list takes them away. When the last one sends the start of the scene itself, the scene begins at that moment.", 16),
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
            "log_file": string("Full path of a console log to compare with. Stays until another map, or an empty text."),
            "log_start": integer("Which start of the scene in the log, from 0. Default: the last one.", 0, 100000),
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
        End::Door => ("door_speed", None, None),
        End::Reset(id) => ("door_reset_delay", Some(*id), None),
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

/// Rows of the comparison at most.
const ROWS: usize = 400;

fn game_json(g: &panel::Game) -> Value {
    let c = &g.result;
    let ((both, biggest, middle), (game, preview)) = (c.sums(), c.alone());
    let row = |r: &Row| {
        json!({
            "what": if r.kind == RowKind::Script { "script_outputs" } else { "input" }, "entity": r.entity,
            "name": r.name, "input": r.input, "game": r.game.map(round), "preview": r.preview.map(round),
            "difference": r.difference().map(round),
        })
    };
    json!({
        "log_file": g.path, "log_lines": g.log.lines.len(), "only_end_read": g.log.cut,
        "starts": c.starts.iter().rev().take(50).rev().map(|s| round(*s)).collect::<Vec<_>>(), "start_count": c.starts.len(),
        "log_start": c.start, "compared_until": round(c.until), "in_both": both, "only_in_game": game,
        "only_in_preview": preview, "biggest_difference": round(biggest), "middle_difference": round(middle),
        "names_not_in_map": c.unknown, "rows": c.rows.iter().take(ROWS).map(row).collect::<Vec<_>>(),
        "more_rows": c.rows.len().saturating_sub(ROWS),
    })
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
    let before = match a.get("before") {
        None => None,
        Some(_) => {
            let one = |text: String| panel::earlier_start(state, &text).ok_or(format!("no start for \"{text}\": use name.Input"));
            Some(a.strings("before", 16)?.into_iter().map(one).collect::<Result<Vec<_>, String>>()?)
        }
    };
    let start = a.opt_u64("log_start", 0, 100_000)?.map(|n| n as usize);
    let log = match a.opt_str("log_file", 1024)? {
        None => None,
        Some("") => Some(None),
        Some(text) => {
            let path = local_path(text)?;
            let log = GameLog::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            if log.lines.is_empty() {
                return Err("the log has no inputs and outputs: type developer 2 in the console before the scene plays".into());
            }
            Some(Some((path, log)))
        }
    };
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
        if let Some(before) = before {
            p.set_before(state, before);
        }
        p.seconds = seconds.unwrap_or(p.seconds);
        p.shown = shown.unwrap_or(p.shown);
        p.auto = auto.unwrap_or(p.auto);
        let t = if simulate { Some(p.simulate_now(state)?) } else { p.timeline.clone() };
        match log {
            Some(None) => p.game = None,
            Some(Some((path, log))) => p.set_game(state, &path, log, start.unwrap_or(usize::MAX)),
            None => {
                if let (Some(start), Some(g)) = (start, &mut p.game) {
                    g.start = start;
                    p.compare(state);
                }
            }
        }
        if let Some(at) = seek {
            p.seek(now, at);
        }
        if let Some(play) = play {
            p.play(now, play);
        }
        Ok::<_, String>((t, p.playhead, p.target.clone(), p.input.clone(), p.who.id(), p.is_old(state)))
    });
    let (timeline, playhead, target, input, who, old) = result?;
    // Without a timeline there is nothing to compare yet.
    let game = panel::with(|p| p.game.as_ref().filter(|_| timeline.is_some()).map(game_json));
    let (before, suggested) = panel::with(|p| {
        let named = |target: &str, input: &str| format!("{target}.{input}");
        let before: Vec<String> = p.before.iter().map(|b| named(&b.0, &b.1)).collect();
        let suggested: Vec<String> = p.suggested.iter().map(|s| named(&s.1, &s.2)).collect();
        (before, suggested)
    });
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
        "warnings": warnings, "game": game, "before": before, "before_suggestions": suggested,
        "before_seconds": timeline.as_ref().map(|t| round(t.lead)),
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
    fn earlier_starts_are_given_by_name() {
        let _lang = hp_app::testing::lang_lock();
        let mut s = state();
        assert!(err(&mut s, "scene_timeline", json!({"before": ["nothing"]})).contains("name.Input"));
        let call = json!({"target": "walk", "input": "BeginSequence", "before": ["go"], "seconds": 4, "simulate": true});
        let r = ok(&mut s, "scene_timeline", call);
        assert_eq!((r["before"].clone(), r["before_suggestions"].clone()), (json!(["go.Trigger"]), json!([])), "{r}");
        assert!(r["before_seconds"].as_f64().is_some_and(|v| (v - 1.0).abs() < 0.06), "the relay waits a second: {r}");
        let r = ok(&mut s, "scene_timeline", json!({"before": ["go.Disable", "#4.OnTrigger"]}));
        assert_eq!(r["before"], json!(["go.Disable", "#4.OnTrigger"]));
        assert_eq!(ok(&mut s, "scene_timeline", json!({"before": []}))["before"], json!([]));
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
        // The same scene from the game.
        let dir = std::env::temp_dir().join(format!("hp_scene_log_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("console.log");
        assert!(err(&mut s, "scene_timeline", json!({"log_file": dir.join("no.log")})).contains("cannot read"));
        std::fs::write(&file, "no times here").expect("write");
        assert!(err(&mut s, "scene_timeline", json!({"log_file": file})).contains("developer 2"));
        let text = "(5.00) input <NULL>: go.Trigger()\n(6.50) input go: walk.BeginSequence()\n(9.0) input : x.Y()\n(60.00) input <NULL>: go.Trigger()\n";
        std::fs::write(&file, text).expect("write");
        let r = ok(&mut s, "scene_timeline", json!({"log_file": file, "log_start": 0}));
        let g = &r["game"];
        assert_eq!((g["starts"].clone(), g["log_start"].as_u64(), g["in_both"].as_u64()), (json!([5.0, 60.0]), Some(0), Some(2)), "{g}");
        let (row, zero) = (&g["rows"][0], g["rows"][1]["difference"].as_f64());
        assert_eq!((row["name"].as_str(), row["game"].as_f64(), zero), (Some("walk"), Some(1.5), Some(0.0)), "{g}");
        assert!((row["difference"].as_f64().expect("both") + 0.5).abs() < 0.06, "{row}");
        assert_eq!(ok(&mut s, "scene_timeline", json!({"log_start": 1}))["game"]["log_start"], 1);
        assert!(ok(&mut s, "scene_timeline", json!({"log_file": ""}))["game"].is_null());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(ok(&mut s, "scene_timeline", json!({"open": false}))["open"], false);
    }
}
