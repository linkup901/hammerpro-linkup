//! CSEET: transition sync tools (changelevel pairs, landmark-area compare, copy from the other map) and the
//! mod map order.

use hp_app::AppState;
use hp_app::settings::PairAnswer;
use hp_app::transition_sync as ts;
use hp_editor::transition::{self as tr, DiffStatus, ItemKind, MapSummary, TransitionCompare, TransitionDiff};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, MAX_NAME, R, edit, obj_json, v3};

domain! { "transitions";
    transition_pairs: Read, "Transition pairs",
        "The level transitions of the open map: its info_landmarks and trigger_changelevels (next map, landmark, \
        whether the pair is confirmed in the mod map order and whether the next map's VMF is in the same folder), \
        the problems of the confirmed pairs (changelevel_target_missing, changelevel_target_no_landmark, \
        changelevel_no_reverse, changelevel_landmark_angles), the map order of the active game (maps, pairs, \
        answers) and the guessed neighbours not answered yet (numbered or lettered names, changelevel links). \
        Transition sync only runs for confirmed pairs: neighbours in the map order, explicit pairs, or guessed \
        pairs answered yes (map_order). Guesses are never made for working copies (review copies, backups, \
        autosaves, compile folders: the mods.new_maps_ignore patterns) or for maps in a test copy of a mod \
        (mods.ignore_paths). The switches are settings (get_settings / set_setting): transitions.suggest_pairs \
        (false: the \"looks like it follows\" prompt never shows) and transitions.live_pair_checks (false: the \
        pair problems are not checked live).",
        {}, [];
    transition_compare: Read, "Compare a transition",
        "Compares the area around an info_landmark in the open map and in the map a trigger_changelevel names \
        (read from the same folder, never written): brushes, displacements, props and lights within radius, in \
        landmark-relative coordinates. Lists the differences (only_here, only_other, changed) with the object ids \
        of both maps, and offset_hint when the same content sits shifted (the landmark is off). Unconfirmed pairs \
        need force.",
        {
            "landmark": string("info_landmark name (default: the landmark of the first trigger_changelevel)."),
            "map": string("The other map (default: the map of a trigger_changelevel using the landmark)."),
            "radius": number("Radius around the landmark in units (default from the settings, 1024).", 16.0, 32768.0),
            "force": boolean("Compare even when the pair is not confirmed in the map order."),
            "limit": limit(), "offset": offset(),
        }, [];
    transition_copy_from_other: Edit, "Copy from the other map",
        "Makes chosen differences of transition_compare match the other map, in the open map only and in one \
        undo step: objects only here are deleted, objects only in the other map are copied here (moved by the \
        landmark offset), changed objects are replaced. The other map is never written. Choose with indices \
        (from transition_compare with the same landmark, map and radius) or with statuses and kinds.",
        {
            "landmark": string("info_landmark name (default: the landmark of the first trigger_changelevel)."),
            "map": string("The other map (default: the map of a trigger_changelevel using the landmark)."),
            "radius": number("Radius around the landmark in units (default from the settings).", 16.0, 32768.0),
            "indices": { "type": "array", "items": { "type": "integer", "minimum": 0 }, "maxItems": 100000, "description": "Difference indices from transition_compare." },
            "statuses": strings("Differences with these statuses: only_here, only_other, changed.", 3),
            "kinds": strings("Only these kinds: brush, displacement, prop, light (default all).", 4),
            "force": boolean("Copy even when the pair is not confirmed in the map order."),
        }, [];
    map_order: Editor, "Mod map order",
        "Reads or sets the mod map order of the active game configuration (stored in the settings): the ordered \
        maps, explicit pairs, and the answers for guessed pairs (yes: sync them, no: not now, never: never offer \
        again). import_folder builds the order from the changelevel targets of the VMFs and BSPs in the open \
        map's folder. Without arguments it returns the order and the pending guesses.",
        {
            "maps": strings("The maps in play order (replaces the list).", 4096),
            "pairs": { "type": "array", "items": { "type": "array", "items": { "type": "string" }, "minItems": 2, "maxItems": 2 }, "maxItems": 4096, "description": "Explicit pairs of maps (replaces them)." },
            "first": string("First map of the pair to answer."),
            "second": string("Second map of the pair to answer."),
            "answer": choice("Answer for the pair first/second.", &["yes", "no", "never", "forget"]),
            "import_folder": boolean("Build the order from the changelevel targets found in the map folder."),
        }, [];
}

fn order_json(state: &AppState) -> Value {
    match ts::order(state) {
        None => json!({ "maps": [], "pairs": [], "answers": {} }),
        Some(o) => json!({ "maps": o.maps, "pairs": o.pairs, "answers": o.answers }),
    }
}

fn suggestions_json(state: &AppState) -> Value {
    json!(
        ts::pending_suggestions(state)
            .iter()
            .map(|s| json!({ "first": s.first, "second": s.second, "reason": s.reason }))
            .collect::<Vec<_>>()
    )
}

fn transition_pairs(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let here = MapSummary::of_document(&state.doc);
    let cur = ts::current_map(&state.doc);
    let changelevels: Vec<Value> = here
        .changelevels
        .iter()
        .map(|c| {
            let found = cur.as_ref().map(|(dir, _)| tr::find_map_file(dir, &c.map).is_some());
            json!({
                "id": c.id,
                "map": c.map,
                "landmark": c.landmark,
                "landmark_here": here.landmark(&c.landmark).map(|l| l.id),
                "confirmed": ts::confirmed(state, &c.map),
                "found": found,
            })
        })
        .collect();
    let issues: Vec<Value> = {
        let doc = &state.doc;
        let order = ts::order(state).cloned().unwrap_or_default();
        tr::pair_issues_in_folder(doc, &|a, b| order.confirmed(a, b))
            .into_iter()
            .map(|i| json!({ "code": i.code, "changelevel": i.changelevel, "map": i.map, "landmark": i.landmark }))
            .collect()
    };
    Ok(ToolResult::json(json!({
        "map": cur.as_ref().map(|(_, n)| n.clone()),
        "folder": cur.as_ref().map(|(d, _)| d.display().to_string()),
        "game": state.settings.game.active_game(),
        "landmarks": here.landmarks.iter().map(|l| json!({ "id": l.id, "name": l.name, "origin": v3(l.origin), "angles": v3(l.angles) })).collect::<Vec<_>>(),
        "changelevels": changelevels,
        "issues": issues,
        "order": order_json(state),
        "suggestions": suggestions_json(state),
    })))
}

struct Resolved {
    other: hp_editor::Document,
    path: std::path::PathBuf,
    map: String,
    cmp: TransitionCompare,
}

fn resolve(state: &AppState, a: &Args<'_>) -> R<Resolved> {
    let here = MapSummary::of_document(&state.doc);
    let lm = a.opt_str("landmark", MAX_NAME)?.map(str::trim).filter(|s| !s.is_empty());
    let map = a.opt_str("map", MAX_NAME)?.map(str::trim).filter(|s| !s.is_empty());
    let landmark = match lm {
        Some(l) => l.to_owned(),
        None => here
            .changelevels
            .iter()
            .find(|c| !c.landmark.is_empty() && map.is_none_or(|m| tr::map_key(m) == tr::map_key(&c.map)))
            .map(|c| c.landmark.clone())
            .ok_or("the map has no trigger_changelevel with a landmark; give landmark and map")?,
    };
    let map = match map {
        Some(m) => m.to_owned(),
        None => here
            .changelevels
            .iter()
            .find(|c| c.landmark.eq_ignore_ascii_case(&landmark) && !c.map.is_empty())
            .map(|c| c.map.clone())
            .ok_or_else(|| format!("no trigger_changelevel uses the landmark \"{landmark}\"; give map"))?,
    };
    if !a.opt_bool("force")?.unwrap_or(false) && !ts::confirmed(state, &map) {
        return Err(format!(
            "\"{}\" is not a confirmed neighbour of this map in the map order: confirm it with map_order (answer yes) or pass force",
            tr::map_key(&map)
        ));
    }
    let current = state.doc.path().or(state.doc.opened_from()).ok_or("save the map first: the other map is read from its folder")?;
    let radius = a.opt_f64("radius", 16.0, 32768.0)?.unwrap_or_else(|| state.settings.transitions.radius());
    let (path, other) = tr::open_paired(current, &map).map_err(|e| e.to_string())?;
    let cmp = tr::compare(&state.doc, &other, &landmark, radius).map_err(|e| e.to_string())?;
    Ok(Resolved { other, path, map, cmp })
}

fn diff_json(i: usize, d: &TransitionDiff) -> Value {
    json!({
        "index": i,
        "kind": d.kind.as_str(),
        "status": d.status.as_str(),
        "here": d.here.map(obj_json),
        "other": d.other.map(obj_json),
        "relative": v3(d.rel),
        "label": d.label,
        "other_label": d.other_label,
    })
}

fn summary_json(r: &Resolved) -> Value {
    let c = &r.cmp;
    json!({
        "map": tr::map_key(&r.map),
        "file": r.path.display().to_string(),
        "landmark": c.landmark,
        "landmark_here": v3(c.here_landmark),
        "landmark_other": v3(c.other_landmark),
        "offset": v3(c.offset()),
        "radius": c.radius,
        "objects_here": c.here_items,
        "objects_other": c.other_items,
        "same": c.same,
        "only_here": c.count(DiffStatus::OnlyHere),
        "only_other": c.count(DiffStatus::OnlyOther),
        "changed": c.count(DiffStatus::Changed),
        "by_kind": {
            "brush": c.count_kind(ItemKind::Brush),
            "displacement": c.count_kind(ItemKind::Displacement),
            "prop": c.count_kind(ItemKind::Prop),
            "light": c.count_kind(ItemKind::Light),
        },
        "offset_hint": c.offset_hint.map(v3),
    })
}

fn transition_compare(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let r = resolve(state, a)?;
    let diffs: Vec<Value> = r.cmp.diffs.iter().enumerate().map(|(i, d)| diff_json(i, d)).collect();
    let (diffs, total) = page(diffs, a)?;
    let mut out = summary_json(&r);
    out["total"] = json!(total);
    out["differences"] = json!(diffs);
    Ok(ToolResult::json(out))
}

fn transition_copy_from_other(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let r = resolve(state, a)?;
    let statuses = a.strings("statuses", 3)?;
    let kinds = a.strings("kinds", 4)?;
    for s in &statuses {
        if !["only_here", "only_other", "changed"].contains(&s.as_str()) {
            return Err(format!("unknown status {s}"));
        }
    }
    for k in &kinds {
        if !["brush", "displacement", "prop", "light"].contains(&k.as_str()) {
            return Err(format!("unknown kind {k}"));
        }
    }
    let chosen: Vec<usize> = match a.get("indices") {
        Some(v) => {
            let list = v.as_array().ok_or("indices must be an array of integers")?;
            let ix: Vec<usize> = list
                .iter()
                .map(|x| x.as_u64().map(|n| n as usize).ok_or("indices must be an array of integers"))
                .collect::<Result<_, _>>()?;
            if let Some(bad) = ix.iter().find(|i| **i >= r.cmp.diffs.len()) {
                return Err(format!("index {bad} does not exist ({} differences)", r.cmp.diffs.len()));
            }
            ix
        }
        None if !statuses.is_empty() => r
            .cmp
            .diffs
            .iter()
            .enumerate()
            .filter(|(_, d)| statuses.iter().any(|s| s == d.status.as_str()))
            .filter(|(_, d)| kinds.is_empty() || kinds.iter().any(|k| k == d.kind.as_str()))
            .map(|(i, _)| i)
            .collect(),
        None => return Err("give indices or statuses".to_owned()),
    };
    let (other, cmp) = (r.other, r.cmp);
    let report = edit(state, "transition_copy_from_other", |doc| doc.copy_from_other(&other, &cmp, &chosen))?;
    state.runtime.health.recheck = true;
    Ok(ToolResult::json(json!({
        "chosen": chosen.len(),
        "removed": report.removed,
        "added": report.added,
        "undo_label": tr::COPY_FROM_OTHER_LABEL,
        "other_map_written": false,
    })))
}

fn map_order(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let mut changed = Vec::new();
    if a.get("maps").is_some() {
        let maps = a.strings("maps", 4096)?;
        ts::order_mut(state).set_maps(maps);
        changed.push("maps");
    }
    if let Some(v) = a.get("pairs") {
        let list = v.as_array().ok_or("pairs must be an array of [first, second]")?;
        let mut pairs = Vec::new();
        for p in list {
            let pair = p.as_array().filter(|p| p.len() == 2).ok_or("each pair is [first, second]")?;
            let s = |i: usize| pair[i].as_str().map(tr::map_key).filter(|m| !m.is_empty()).ok_or("map names are strings");
            pairs.push([s(0)?, s(1)?]);
        }
        ts::order_mut(state).pairs = pairs;
        changed.push("pairs");
    }
    if let Some(ans) = a.opt_enum("answer", &["yes", "no", "never", "forget"])? {
        let first = a.str("first", MAX_NAME)?.to_owned();
        let second = a.str("second", MAX_NAME)?.to_owned();
        if tr::map_key(&first) == tr::map_key(&second) || tr::map_key(&first).is_empty() {
            return Err("first and second must be two different maps".to_owned());
        }
        match ans.as_str() {
            "yes" => ts::answer(state, &first, &second, PairAnswer::Yes),
            "no" => ts::answer(state, &first, &second, PairAnswer::No),
            "never" => ts::answer(state, &first, &second, PairAnswer::Never),
            _ => {
                let key = hp_app::settings::transitions::pair_key(&first, &second);
                ts::order_mut(state).answers.remove(&key);
            }
        }
        changed.push("answer");
    }
    if a.opt_bool("import_folder")?.unwrap_or(false) {
        if ts::current_map(&state.doc).is_none() {
            return Err("save the map first: the order is read from its folder".to_owned());
        }
        ts::import_from_folder(state);
        changed.push("import_folder");
    }
    if !changed.is_empty() {
        state.runtime.health.recheck = true;
    }
    Ok(ToolResult::json(json!({
        "game": state.settings.game.active_game(),
        "changed": changed,
        "order": order_json(state),
        "suggestions": suggestions_json(state),
    })))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::ok;
    use super::super::tools_settings::script_set;

    #[test]
    fn both_transition_switches_are_read_and_set_over_mcp() {
        let _lang = hp_app::testing::lang_lock();
        let mut s = hp_app::testing::test_state();
        let ctx = egui::Context::default();
        let table = ok(&mut s, "get_settings", json!({ "path": "transitions" }));
        assert_eq!(table["value"]["suggest_pairs"], true);
        assert_eq!(table["value"]["live_pair_checks"], true);
        let all = ok(&mut s, "get_settings", json!({}));
        assert!(
            !all["read_only"].as_array().unwrap().iter().any(|p| p.as_str().is_some_and(|p| p.starts_with("transitions"))),
            "the transition settings can be set"
        );
        for key in ["suggest_pairs", "live_pair_checks"] {
            let path = format!("transitions.{key}");
            s.settings_dirty = false;
            script_set(&mut s, &ctx, &path, "false").expect("set_setting");
            assert_eq!(ok(&mut s, "get_settings", json!({ "path": path }))["value"], false);
            assert!(s.settings_dirty, "{path} is saved with the settings");
        }
        assert!(!s.settings.transitions.suggest_pairs && !s.settings.transitions.live_pair_checks);
        assert!(!hp_app::transition_sync::prompt_allowed(&s), "the prompt is off");
        script_set(&mut s, &ctx, "transitions.suggest_pairs", "true").expect("set_setting");
        assert!(s.settings.transitions.suggest_pairs);
        assert!(!s.settings.transitions.live_pair_checks, "the other switch is left alone");
        assert!(script_set(&mut s, &ctx, "transitions.suggest_pairs", "\"sometimes\"").is_err(), "not a boolean");
        let pairs = ok(&mut s, "transition_pairs", json!({}));
        assert!(pairs["suggestions"].as_array().unwrap().is_empty(), "an unsaved map has no guesses");
    }
}
