//! CSEET Review and approvals over MCP: list, read, preview, tick, approve and reject the proposals of the
//! open map, read its decision history, run any map edit staged, and the evidence pictures (taken here, where
//! the 3D view can be rendered).

use hp_app::AppState;
use hp_app::review::{self, Evidence, Proposal, Source};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, MAX_NAME, Outcome, R};

/// Changes listed per proposal by get_proposal at most.
const MAX_ITEMS: u64 = 2000;

domain! { "review and approvals";
    list_proposals: Read, "List proposals waiting for review",
        "The proposals of the open map waiting in the Review panel (Map > Review and approvals): automatic fixes \
        (Smart ground, Smart Seamless, auto nodraw, model fixer, edict optimizer, Repair ids, lighting fixes, \
        problem fixes) staged while \"Stage automatic fixes for review\" is on, AI map edits staged in the Ask AI \
        permission mode, and calls made with stage_tool_call. Each has an id, its source and tool, a title, counts \
        (added, removed, changed objects), how many changes are ticked, and whether its evidence picture of the 3D \
        view is ready. Also gives whether staging is on.",
        {}, [];
    get_proposal: Read, "Read a proposal",
        "One proposal: every change (index, kind solid/entity/group/world, object id, added/removed/changed, label, \
        what changed, ticked), its bounds, and its evidence picture of the 3D view (an image, when ready and \
        evidence is true).",
        {
            "id": integer("Proposal id (list_proposals).", 1, i64::MAX),
            "limit": integer("Changes listed at most (default 200).", 1, MAX_ITEMS as i64),
            "evidence": boolean("Also return the evidence picture (default true)."),
        }, ["id"];
    preview_proposal: Read, "Preview a proposal",
        "Select the objects of a proposal that are in the map and draw its ghost in the views (orange: before, \
        green: after its ticked changes). The map is not changed.",
        { "id": integer("Proposal id.", 1, i64::MAX) }, ["id"];
    set_proposal_items: Edit, "Tick changes of a proposal",
        "Tick or untick changes of a proposal for a partial approval (approve_proposal without items approves the \
        ticked ones).",
        {
            "id": integer("Proposal id.", 1, i64::MAX),
            "items": { "type": "array", "items": { "type": "integer", "minimum": 0 }, "maxItems": MAX_ITEMS, "description": "Change indices (get_proposal). Default: all." },
            "ticked": boolean("Tick (true) or untick (false)."),
        }, ["id", "ticked"];
    approve_proposal: Edit, "Approve a proposal",
        "Apply a proposal (all, the ticked changes, or the given items) as one undo step; the changed objects go \
        into the visgroup \"Approved: <source>\". Changes not approved are rejected. Changes whose object was \
        edited since the proposal are left out and listed, unless force. The decision is logged in the map's \
        sidecar (review_history).",
        {
            "id": integer("Proposal id.", 1, i64::MAX),
            "items": { "type": "array", "items": { "type": "integer", "minimum": 0 }, "maxItems": MAX_ITEMS, "description": "Only these change indices. Default: the ticked ones (all, unless set_proposal_items unticked some)." },
            "force": boolean("Also apply changes whose object was edited since (default false)."),
            "note": string("A note kept in the history."),
        }, ["id"];
    reject_proposal: Edit, "Reject a proposal",
        "Drop a proposal: the map is not changed. The decision is logged in the map's sidecar.",
        {
            "id": integer("Proposal id.", 1, i64::MAX),
            "note": string("A note kept in the history."),
        }, ["id"];
    review_history: Read, "Review decisions of the map",
        "The decisions taken on the open map's proposals, newest first (kept in its sidecar): when (unix seconds), \
        proposal, source, tool, title, decision (approved, partial, rejected, dropped), changes, applied, \
        conflicts, note.",
        { "limit": limit() }, [];
    stage_tool_call: Edit, "Run a map edit staged for review",
        "Run any map-editing tool without changing the map: what it would change becomes a proposal of the \
        Review panel (whatever the staging setting). Returns the tool's own result with staged_for_review \
        (proposal id and counts). Tools that run in the background are not staged.",
        {
            "tool": string("The tool to run, e.g. smart_ground, smart_sew, fix_problems, move_objects."),
            "arguments": { "type": "object", "description": "Its arguments." },
            "title": string("Title of the proposal (default: the source and tool)."),
            "source": choice("What the proposal is filed under (default: the tool's fix, else mcp).", &["smart_ground", "smart_seamless", "auto_nodraw", "model_fix", "edict_optimizer", "repair_ids", "lighting", "problem_fix", "mcp"]),
        }, ["tool"];
    set_review_settings: Edit, "Turn staging for review on or off",
        "\"Stage automatic fixes for review\" (Settings > Checks and automation, off by default), for all maps or \
        this map. On: automatic fixes, and AI map edits in the Ask AI permission mode, become proposals.",
        {
            "enabled": boolean("On or off."),
            "scope": choice("All maps (default) or this map.", &["global", "map"]),
        }, ["enabled"];
}

fn proposal_json(p: &Proposal) -> Value {
    let c = p.staged.counts();
    json!({
        "id": p.id,
        "source": p.source.id(),
        "tool": p.tool,
        "title": p.title,
        "created": p.created,
        "changes": p.staged.items.len(),
        "added": c.added,
        "removed": c.removed,
        "changed": c.changed,
        "solids": c.solids,
        "entities": c.entities,
        "ticked": p.checked.iter().filter(|x| **x).count(),
        "visgroup": p.visgroup(),
        "evidence": p.evidence.as_ref().map(|e| json!({ "width": e.width, "height": e.height, "file": e.file.as_ref().map(|f| f.display().to_string()) })),
    })
}

fn id_of(a: &Args<'_>) -> R<u64> {
    a.opt_u64("id", 1, u64::MAX)?.ok_or_else(|| "id is required".to_owned())
}

fn indices(a: &Args<'_>) -> R<Option<Vec<usize>>> {
    let Some(v) = a.get("items") else { return Ok(None) };
    let list = v.as_array().ok_or("items must be an array of indices")?;
    let out: Vec<usize> = list.iter().filter_map(Value::as_u64).map(|i| i as usize).collect();
    if out.len() != list.len() {
        return Err("items must be change indices (get_proposal)".into());
    }
    Ok(Some(out))
}

fn list_proposals(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let list: Vec<Value> = review::pending(state).map(proposal_json).collect();
    Ok(ToolResult::json(json!({
        "staging": review::staging_on(state),
        "count": list.len(),
        "proposals": list,
    })))
}

fn get_proposal(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = id_of(a)?;
    let limit = a.opt_u64("limit", 1, MAX_ITEMS)?.unwrap_or(200) as usize;
    let p = review::get(state, id).ok_or_else(|| format!("no proposal {id} for this map (list_proposals)"))?;
    let items: Vec<Value> = p
        .staged
        .items
        .iter()
        .enumerate()
        .take(limit)
        .map(|(i, it)| {
            json!({
                "index": i,
                "kind": it.kind(),
                "object": it.id(),
                "change": it.change().id(),
                "label": it.label(),
                "details": it.details(),
                "ticked": p.checked.get(i).copied().unwrap_or(false),
            })
        })
        .collect();
    let mut out = proposal_json(p);
    out["items"] = json!(items);
    out["truncated"] = json!(p.staged.items.len() > limit);
    out["bounds"] = json!(p.staged.bounds().map(|b| json!({ "min": b.min.to_array(), "max": b.max.to_array() })));
    let mut r = ToolResult::json(out);
    if a.opt_bool("evidence")?.unwrap_or(true)
        && let Some(ev) = &p.evidence
        && let Ok(png) = super::tools::encode_png(ev.width, ev.height, ev.rgba.clone())
    {
        let pic = ToolResult::png(&png, format!("evidence of proposal {id}"));
        r.content.extend(pic.content);
    }
    Ok(r)
}

fn preview_proposal(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = id_of(a)?;
    let selected = review::preview(state, id)?;
    state.runtime.review.show_panel = true;
    Ok(ToolResult::json(json!({ "id": id, "selected": selected, "ghost": true })))
}

fn set_proposal_items(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = id_of(a)?;
    let on = a.opt_bool("ticked")?.ok_or("ticked is required")?;
    let n = review::get(state, id).ok_or_else(|| format!("no proposal {id} for this map"))?.checked.len();
    let items = indices(a)?.unwrap_or_else(|| (0..n).collect());
    review::set_checked(state, id, &items, on)?;
    let p = review::get(state, id).ok_or("gone")?;
    Ok(ToolResult::json(json!({ "id": id, "ticked": p.chosen() })))
}

fn approve_proposal(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = id_of(a)?;
    let items = indices(a)?;
    let force = a.opt_bool("force")?.unwrap_or(false);
    let note = a.opt_str("note", 500)?.unwrap_or("");
    let done = review::approve(state, id, items.as_deref(), force, note)?;
    Ok(ToolResult::json(json!({
        "id": id,
        "decision": done.decision.decision,
        "applied": done.report.applied,
        "conflicts": done.report.conflicts.iter().map(|(i, why)| json!({ "index": i, "reason": why })).collect::<Vec<_>>(),
        "visgroup": done.report.visgroup,
        "undo": "one undo step",
    })))
}

fn reject_proposal(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = id_of(a)?;
    let note = a.opt_str("note", 500)?.unwrap_or("");
    let d = review::reject(state, id, note)?;
    Ok(ToolResult::json(json!({ "id": id, "decision": d.decision })))
}

fn review_history(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let limit = a.opt_u64("limit", 1, hp_mcp::tools::MAX_LIST as u64)?.unwrap_or(100) as usize;
    let log = review::history(state);
    let rows: Vec<Value> = log.iter().rev().take(limit).map(|d| json!(d)).collect();
    Ok(ToolResult::json(json!({ "total": log.len(), "decisions": rows })))
}

fn stage_tool_call(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let tool = a.opt_str("tool", MAX_NAME)?.ok_or("tool is required")?.trim().to_owned();
    if super::netsec::NEVER_STAGED.contains(&tool.as_str()) {
        return Err(format!("{tool} cannot be staged"));
    }
    if super::netsec::level_of(&tool) != hp_app::settings::AiLevel::EditMap {
        return Err(format!("{tool} is not a map edit: only map-editing tools can be staged"));
    }
    let args = a.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let source = match a.opt_str("source", MAX_NAME)? {
        Some(s) => Source::parse(s).ok_or("unknown source")?,
        None => Source::of_tool(&tool).unwrap_or(Source::Mcp),
    };
    let title = a.opt_str("title", MAX_NAME)?.map(str::to_owned);
    Ok(super::tools::run_staged(state, &tool, &args, source, title.as_deref()))
}

fn set_review_settings(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    use hp_app::automation::{self as auto, Scope};
    let on = a.opt_bool("enabled")?.ok_or("enabled is required")?;
    let scope = match a.opt_enum("scope", &["global", "map"])?.as_deref() {
        Some("map") => Scope::Map,
        _ => Scope::Global,
    };
    auto::edit(state, scope, |l| auto::set(l, auto::STAGE_FOR_REVIEW, "enabled", if on { "on" } else { "off" }))?;
    Ok(ToolResult::json(json!({ "staging": review::staging_on(state) })))
}

/// Takes the evidence picture of the proposals waiting for one (each frame, one at most): the 3D view framed on
/// what the proposal changes, with its ghost drawn, saved under the cache folder.
pub(crate) fn capture_evidence(state: &mut AppState) {
    use hp_ui_viewports::params::{RenderConfig, view_info, view_options, view_params};
    let Some(&id) = state.runtime.review.evidence_wanted.first() else { return };
    state.runtime.review.evidence_wanted.remove(0);
    let Some(p) = review::get(state, id) else { return };
    let Some(bounds) = p.staged.bounds() else { return };
    let [before, after] = p.staged.ghost(None);
    let (w, h) = review::EVIDENCE_SIZE;
    let mut cameras = state.cameras;
    cameras.cam3d.frame_box(bounds.min, bounds.max);
    let opts = state.scene_options();
    let cfg = RenderConfig::from_state(state);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32));
    let view = view_info(0, hp_app::ViewKind::Perspective, rect, &cameras, &cfg, 1.0);
    let mut overlay = hp_render::Overlay::default();
    let line = |[a, b]: &[glam::DVec3; 2], color| hp_render::OverlayLine { a: a.as_vec3().to_array(), b: b.as_vec3().to_array(), color };
    overlay.lines_on_top.extend(before.iter().map(|s| line(s, hp_ui_viewports::layers::review::BEFORE_COLOR)));
    overlay.lines_on_top.extend(after.iter().map(|s| line(s, hp_ui_viewports::layers::review::AFTER_COLOR)));
    let map_key = hp_app::sidecar::map_key(state.doc.path());
    let AppState { assets, doc, gfx, .. } = state;
    let Some(gfx) = gfx.as_mut() else {
        // No renderer (yet): try again later.
        state.runtime.review.evidence_wanted.push(id);
        return;
    };
    const VIEW: u32 = 0x5245_5600;
    assets.sync_scene(doc, gfx, &opts);
    gfx.renderer.set_view_options(VIEW, view_options(&view, &cfg));
    gfx.renderer.render_view(VIEW, &view_params(&view, &cfg), &overlay);
    let pixels = gfx.renderer.read_view_rgba8(VIEW);
    gfx.renderer.remove_view(VIEW);
    let Ok((pw, ph, mut rgba)) = pixels else { return };
    for px in rgba.chunks_exact_mut(4) {
        px[3] = 255;
    }
    let dir = hp_app::settings::Settings::cache_dir().join("review").join(map_key);
    let file = std::fs::create_dir_all(&dir).ok().and_then(|()| {
        let f = dir.join(format!("proposal_{id}.png"));
        let png = super::tools::encode_png(pw, ph, rgba.clone()).ok()?;
        std::fs::write(&f, png).ok().map(|()| f)
    });
    if let Some(p) = review::get_mut(state, id) {
        p.evidence = Some(Evidence { width: pw, height: ph, rgba, file });
        state.runtime.review.serial += 1;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    #[test]
    fn staged_tools_wait_for_approval() {
        let mut s = hp_app::testing::test_state();
        let bounds = hp_geom::Aabb::new(glam::DVec3::ZERO, glam::DVec3::splat(64.0));
        let id = s.doc.create_primitive(&hp_geom::PrimitiveParams { bounds, ..Default::default() }, hp_editor::Owner::World).unwrap()[0];
        let before = s.doc.history_len();
        let r = ok(
            &mut s,
            "stage_tool_call",
            json!({ "tool": "move_objects", "arguments": { "ids": [id], "offset": [32, 0, 0] }, "title": "Move it" }),
        );
        let pid = r["staged_for_review"]["proposal"].as_u64().expect("a proposal");
        assert_eq!(s.doc.history_len(), before, "the map is not changed");
        let list = ok(&mut s, "list_proposals", json!({}));
        assert_eq!(list["count"], 1);
        assert_eq!(list["proposals"][0]["title"], "Move it");
        let p = ok(&mut s, "get_proposal", json!({ "id": pid, "evidence": false }));
        assert_eq!(p["items"][0]["change"], "changed");
        ok(&mut s, "preview_proposal", json!({ "id": pid }));
        ok(&mut s, "set_proposal_items", json!({ "id": pid, "ticked": false }));
        err(&mut s, "approve_proposal", json!({ "id": pid }));
        let r = ok(&mut s, "approve_proposal", json!({ "id": pid, "items": [0], "note": "fine" }));
        assert_eq!(r["applied"], 1);
        assert_eq!(s.doc.history_len().0, before.0 + 1);
        let h = ok(&mut s, "review_history", json!({}));
        assert_eq!(h["decisions"][0]["note"], "fine");
        err(&mut s, "reject_proposal", json!({ "id": pid }));
        err(&mut s, "stage_tool_call", json!({ "tool": "save_map" }));
        err(&mut s, "stage_tool_call", json!({ "tool": "get_map_info" }));
    }

    #[test]
    fn the_setting_stages_fix_tools() {
        let mut s = hp_app::testing::test_state();
        ok(&mut s, "set_review_settings", json!({ "enabled": true }));
        let a = ok(&mut s, "get_automation", json!({}));
        assert!(a["toggles"].as_array().unwrap().iter().any(|t| t["id"] == "stage_for_review" && t["enabled"] == true));
        let r = ok(&mut s, "list_proposals", json!({}));
        assert_eq!(r["staging"], true);
        ok(&mut s, "set_review_settings", json!({ "enabled": false }));
    }
}
