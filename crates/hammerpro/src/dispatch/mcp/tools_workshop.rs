//! CSEET: Prep for Workshop. Audits the mod against a Workshop target's built-in rules (offline), reports with a
//! recommended release shape, applies automatic fixes to a staging copy only (dry_run first), and keeps the
//! checklist. Nothing here uploads or publishes.

use std::path::PathBuf;

use hp_app::AppState;
use hp_mcp::protocol::ToolResult;
use hp_workshop::{self as ws, AuditOptions, Checklist, FixOptions};
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, R};

const MAX_PATH: usize = 1024;

/// File and folder arguments must be absolute (relative paths would land in the working folder).
fn abs_path(key: &str, raw: &str) -> R<PathBuf> {
    let p = PathBuf::from(raw.trim());
    if !p.is_absolute() {
        return Err(format!("{key} must be an absolute path"));
    }
    Ok(p)
}

domain! { "workshop";
    workshop_targets: Read, "Workshop targets",
        "The Workshop targets Prep for Workshop knows (HL2 2024+, HL2 episodes, Garry's Mod, L4D2, Portal 2, TF2, \
        CS2) from its built-in rule table: addon format, allowed file types, size limit, what loads, what cannot \
        ship, uploader, thumbnail, BSP and static prop versions, notes, and the source URL of every rule \
        (confirmed false = community guide or observation, not an official Valve page). id returns one target.",
        { "id": string("One target id (hl2, hl2ep, gmod, l4d2, portal2, tf2, cs2).") }, [];
    workshop_audit: Read, "Run the Workshop audit",
        "Audits a mod folder (read only) for a Workshop target: per map custom entities (not in the target's stock \
        FGD), custom shaders, BSP and static prop versions, packed overrides; for the release stock file overrides \
        (the Mansion 4 mistake), unprefixed files, missing and unused assets, transitions leading outside, chapters \
        and menu files, captions, VScript, custom game code (bin DLLs), size. Returns counts, the recommended release \
        shape and the items (read them in full with workshop_report). maps empty = whole campaign. What a map \
        needs is resolved by the same dependency resolver as get_dependency_report and collect_map_assets, from \
        the compiled BSP. Entries unticked in Map assets (list_map_assets, saved with each VMF) are left out on \
        purpose: not missing, not unused, never staged; workshop_ticks lists what the audit would tick or untick.",
        {
            "target": string("Target id (workshop_targets)."),
            "mod_dir": string("Mod folder (default: the active game configuration's game folder)."),
            "maps": strings("Map names to audit (default: every map in maps/ minus exclude).", 4096),
            "prefix": string("The mod's file prefix (default: guessed from the map names)."),
            "game_install_dir": string("The target game's install folder (default: found in the Steam libraries)."),
            "exclude": strings("Glob patterns of maps left out of a whole-campaign audit (default *_review*, *_rv_*, sst_*, *_test*).", 256),
            "vmf_dirs": strings("Folders holding the maps' VMFs (absolute), to find each map's Map assets ticks (default: the open map's folder).", 16),
        }, ["target"];
    workshop_report: Read, "Workshop report",
        "The last Workshop audit: items with severity, why, files and the action (auto fix, user task with steps, \
        or decision with choices), map summaries, release shape, sizes and rule sources. format markdown returns \
        the report text with the checklist ticks.",
        {
            "format": choice("json (default) or markdown.", &["json", "markdown"]),
            "severity": choice("Only this severity.", &["blocker", "warning", "info"]),
            "map": string("Only items of this map."),
            "files": integer("Files listed per item (default 20).", 0, 200),
            "limit": limit(), "offset": offset(),
        }, [];
    workshop_decide: Editor, "Answer a Workshop decision",
        "Answers a decision item of the last report (release_shape, stock_overrides, mount_mode, pack_format) with \
        one of its choices. apply_fixes and the checklist use the answers.",
        { "id": string("Decision item id."), "choice": string("One of the item's choices.") }, ["id", "choice"];
    workshop_apply_fixes: Editor, "Apply Workshop fixes to staging",
        "Applies the automatic fixes of the last report to a staging copy (never the mod folder, which must not \
        contain the staging folder): copies what ships, prefix renames of textures with VMT references rewritten, \
        strips unused files, drops blocked types and chapter/menu/caption files, packs a folder and/or VPK, writes \
        addoninfo.txt or addon.json, makes placeholder preview images, checks the size. dry_run (default true) \
        only reports what would happen.",
        {
            "staging_dir": string("Empty folder (or one made by Prep for Workshop) for the staging copy."),
            "fixes": strings("Fixes to apply: prefix_rename, strip_unused, drop_blocked_files, pack, metadata, thumbnails, size_check (default all).", 7),
            "dry_run": boolean("Only report (default true)."),
            "addon_name": string("Addon folder/VPK name (default: the prefix)."),
        }, ["staging_dir"];
    workshop_checklist: Editor, "Workshop checklist",
        "The re-runnable release checklist (one entry per report item and map; automatic checks tick themselves \
        when a re-run no longer reports them): reads it, ticks entries (key = item id or id@map), syncs it with the \
        last report, and exports the report with ticks as markdown. Stored as JSON at checklist_path.",
        {
            "checklist_path": string("The checklist JSON file (for example inside the staging folder)."),
            "set_key": string("Entry to tick or untick."),
            "done": boolean("Value for set_key (default true)."),
            "sync": boolean("Merge the last report into the checklist (default true when a report exists)."),
            "export_markdown_path": string("Write the report with ticks as markdown here."),
            "include_release": boolean("Also return the open map's release checklist rows (get_release_checklist; default true)."),
        }, ["checklist_path"];
    workshop_ticks: Editor, "Workshop tick suggestions",
        "What the last Workshop audit would tick or untick in the Map assets tick list (pack only ticked entries), \
        each with its reason: untick files that have the path of a stock file or a type the target does not \
        accept; tick again files a map uses that stock does not have. Also lists the files left out on purpose. \
        apply true writes the suggestions into the open map's Map assets ticks (saved with the map, the mod \
        folder is not touched); the user confirms them in Map information > Map assets.",
        { "apply": boolean("Write the suggestions into the open map's Map assets ticks (default false)."), "limit": limit(), "offset": offset() }, [];
    show_workshop: Editor, "Show Prep for Workshop",
        "Same as open_release_window with tab workshop: opens (or closes with open false) the Release window on \
        the Prep for Workshop tab: target picker, scope, report, decisions as buttons, tick suggestions, fixes \
        with dry run, and the checklist. Kept as the old name of that call.",
        { "open": boolean("Open (default) or close.") }, [];
}

fn mod_dir_of(state: &AppState, a: &Args<'_>) -> R<PathBuf> {
    if let Some(p) = a.opt_str("mod_dir", MAX_PATH)? {
        return abs_path("mod_dir", p);
    }
    state
        .settings
        .game
        .active_profile()
        .map(|p| p.game_dir)
        .filter(|p| p.is_dir())
        .ok_or_else(|| "mod_dir is required (the active game configuration has no game folder)".to_owned())
}

fn workshop_targets(_state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    if let Some(id) = a.opt_str("id", 32)? {
        let t = ws::target(id).ok_or_else(|| format!("unknown target {id}"))?;
        return Ok(ToolResult::json(json!({ "target": t, "researched": ws::rules::researched() })));
    }
    let list: Vec<Value> = ws::rules()
        .iter()
        .map(|t| json!({ "id": t.id, "name": t.name, "app_id": t.app_id, "format": t.format, "metadata_file": t.metadata_file,
            "size_limit_mb": t.size_limit_mb, "uploader": t.uploader, "supported": t.supported(), "sources": t.sources.len() }))
        .collect();
    Ok(ToolResult::json(json!({ "targets": list, "researched": ws::rules::researched() })))
}

pub(crate) fn run_audit_into_session(opts: AuditOptions, ticks: &hp_ui_mapping::workshop::TickSource) -> R<Value> {
    let report = hp_ui_mapping::workshop::run_audit(&opts, ticks)?;
    let (b, w, i) = report.counts();
    let summary = json!({
        "target": report.target, "scope": report.scope, "maps": report.maps.len(), "prefix": report.prefix,
        "blockers": b, "warnings": w, "info": i, "shape": report.shape.id(), "shape_why": report.shape_why,
        "shipped_files": report.shipped_files, "shipped_mb": report.shipped_bytes >> 20,
        "unused_files": report.unused_files, "unused_mb": report.unused_bytes >> 20,
        "left_out_files": report.left_out.len(), "tick_suggestions": report.ticks.len(),
        "stock_checked": report.stock_checked, "fgd_checked": report.fgd_checked, "game_install": report.game_install,
        "items": report.items.iter().map(|it| json!({ "id": it.id, "map": it.map, "severity": it.severity, "title": it.title })).collect::<Vec<_>>(),
    });
    let mut s = ws::session();
    s.report = Some(report);
    s.last_options = Some(opts);
    Ok(summary)
}

fn workshop_audit(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let target = a.str("target", 32)?.to_owned();
    ws::target(&target).ok_or_else(|| format!("unknown target {target} (workshop_targets lists them)"))?;
    let opts = AuditOptions {
        target,
        mod_dir: mod_dir_of(state, a)?,
        maps: a.strings("maps", 4096)?,
        prefix: a.opt_str("prefix", 64)?.map(str::to_owned),
        game_install: a.opt_str("game_install_dir", MAX_PATH)?.map(PathBuf::from),
        steam_libraries: Vec::new(),
        exclude: a.strings("exclude", 256)?,
    };
    let mut dirs = Vec::new();
    for d in a.strings("vmf_dirs", MAX_PATH)? {
        dirs.push(abs_path("vmf_dirs", &d)?);
    }
    let ticks = hp_ui_mapping::workshop::TickSource::of(state, &dirs);
    Ok(ToolResult::json(run_audit_into_session(opts, &ticks)?))
}

fn no_report() -> String {
    "no Workshop audit yet: run workshop_audit first".to_owned()
}

fn workshop_report(_state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let s = ws::session();
    let report = s.report.as_ref().ok_or_else(no_report)?;
    if a.opt_enum("format", &["json", "markdown"])?.as_deref() == Some("markdown") {
        let decisions = s.decisions.clone();
        let md = report.to_markdown(&|id, _| decisions.contains_key(id));
        return Ok(ToolResult::text(md));
    }
    let sev = a.opt_enum("severity", &["blocker", "warning", "info"])?;
    let map = a.opt_str("map", 128)?.map(str::to_ascii_lowercase);
    let nfiles = a.opt_u64("files", 0, 200)?.unwrap_or(20) as usize;
    let items: Vec<Value> = report
        .items
        .iter()
        .filter(|i| sev.as_deref().is_none_or(|s| format!("{:?}", i.severity).eq_ignore_ascii_case(s)))
        .filter(|i| map.as_deref().is_none_or(|m| i.map.as_deref() == Some(m)))
        .map(|i| {
            let mut v = serde_json::to_value(i).unwrap_or(Value::Null);
            if let Some(f) = v.get_mut("files").and_then(Value::as_array_mut) {
                f.truncate(nfiles);
            }
            if let Some(d) = s.decisions.get(&i.id) {
                v["answer"] = json!(d);
            }
            v
        })
        .collect();
    let (page_items, total) = page(items, a)?;
    Ok(ToolResult::json(json!({
        "target": report.target, "target_name": report.target_name, "mod_dir": report.mod_dir, "scope": report.scope,
        "prefix": report.prefix, "shape": report.shape.id(), "shape_why": report.shape_why, "maps": report.maps,
        "shipped_files": report.shipped_files, "shipped_bytes": report.shipped_bytes, "unused_files": report.unused_files,
        "unused_bytes": report.unused_bytes, "left_out_files": report.left_out.len(), "tick_suggestions": report.ticks.len(), "size_limit_mb": report.size_limit_mb, "stock_checked": report.stock_checked,
        "fgd_checked": report.fgd_checked, "sources": report.sources, "rules_researched": report.rules_researched,
        "decisions": s.decisions, "items": page_items, "total_items": total,
    })))
}
fn workshop_decide(_state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = a.str("id", 64)?;
    let choice = a.str("choice", 64)?;
    let mut s = ws::session();
    let report = s.report.as_ref().ok_or_else(no_report)?;
    let item = report.items.iter().find(|i| i.id == id).ok_or_else(|| format!("no item {id} in the report"))?;
    let ws::Action::Decision { choices, .. } = &item.action else {
        return Err(format!("{id} is not a decision"));
    };
    if !choices.iter().any(|c| c == choice) {
        return Err(format!("choice must be one of: {}", choices.join(", ")));
    }
    s.decisions.insert(id.to_owned(), choice.to_owned());
    Ok(ToolResult::json(json!({ "decisions": s.decisions })))
}

fn workshop_apply_fixes(_state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let staging = abs_path("staging_dir", a.str("staging_dir", MAX_PATH)?)?;
    let fixes = a.strings("fixes", 7)?;
    if let Some(bad) = fixes.iter().find(|f| !ws::fix::ALL_FIXES.contains(&f.as_str())) {
        return Err(format!("unknown fix {bad} (one of {})", ws::fix::ALL_FIXES.join(", ")));
    }
    let dry_run = a.opt_bool("dry_run")?.unwrap_or(true);
    let addon_name = a.opt_str("addon_name", 64)?.unwrap_or("").to_owned();
    let mut s = ws::session();
    let report = s.report.clone().ok_or_else(no_report)?;
    let opts = FixOptions { staging, fixes, dry_run, addon_name, decisions: s.decisions.clone() };
    let res = ws::apply_fixes(&report, &opts)?;
    s.last_fix = Some(res.clone());
    Ok(ToolResult::json(serde_json::to_value(&res).map_err(|e| e.to_string())?))
}

fn workshop_checklist(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let path = abs_path("checklist_path", a.str("checklist_path", MAX_PATH)?)?;
    let sync = a.opt_bool("sync")?.unwrap_or(true);
    let done = a.opt_bool("done")?.unwrap_or(true);
    let set_key = a.opt_str("set_key", 128)?.map(str::to_owned);
    let export = a.opt_str("export_markdown_path", MAX_PATH)?.map(|p| abs_path("export_markdown_path", p)).transpose()?;
    let mut cl = Checklist::load(&path);
    let s = ws::session();
    let report = s.report.clone();
    for (k, v) in &s.decisions {
        cl.decide(k, v);
    }
    drop(s);
    if let Some(r) = &report {
        if sync {
            cl.sync(r);
        }
    }
    if let Some(k) = &set_key {
        cl.set(k, done)?;
    }
    cl.save(&path)?;
    let mut exported = None;
    if let Some(p) = export {
        let r = report.as_ref().ok_or_else(no_report)?;
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&p, cl.to_markdown(r)).map_err(|e| e.to_string())?;
        exported = Some(p.display().to_string());
    }
    // The other checklist (per map: compiled, leak free, lit ...) comes from the Release window, as it has it.
    let release = if a.opt_bool("include_release")?.unwrap_or(true) && state.doc.path().is_some() && state.settings.game.is_gmod() {
        match &state.runtime.content.checklist {
            Some(rows) => json!({ "gathering": false,
                "rows": rows.iter().map(|r| json!({ "label": r.label, "status": r.status, "detail": r.detail })).collect::<Vec<_>>() }),
            None => {
                state.runtime.content.checklist_requested = true;
                json!({ "gathering": true, "note": "Call workshop_checklist or get_release_checklist again in a moment." })
            }
        }
    } else {
        Value::Null
    };
    Ok(ToolResult::json(json!({
        "checklist_path": path.display().to_string(), "runs": cl.runs, "entries": cl.entries, "decisions": cl.decisions,
        "per_map": cl.per_map(), "exported": exported, "release_checklist": release,
    })))
}

fn workshop_ticks(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let apply = a.opt_bool("apply")?.unwrap_or(false);
    let (ticks, left_out) = {
        let s = ws::session();
        let r = s.report.as_ref().ok_or_else(no_report)?;
        (r.ticks.clone(), r.left_out.clone())
    };
    let applied = if apply {
        if state.doc.path().is_none() {
            return Err("save the map first: the ticks are saved with the map (save_map with a name)".to_owned());
        }
        let (off, on) = hp_ui_mapping::workshop::apply_ticks(state, &ticks);
        json!({ "unticked": off, "ticked": on })
    } else {
        Value::Null
    };
    let (page_items, total) = page(ticks, a)?;
    Ok(ToolResult::json(json!({ "suggestions": page_items, "total": total, "left_out": left_out, "applied": applied })))
}

/// Opens or closes the Release window on the Prep for Workshop tab (the one entry point).
pub(crate) fn open_tab(state: &mut AppState, open: bool) -> Value {
    state.runtime.content.release_open = open;
    if open {
        state.runtime.content.release_tab = Some(hp_ui_mapping::workshop::TAB);
    }
    json!({ "open": open, "window": "release", "tab": hp_ui_mapping::workshop::TAB })
}

fn show_workshop(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let open = a.opt_bool("open")?.unwrap_or(true);
    let mut v = open_tab(state, open);
    v["renamed_to"] = json!("open_release_window");
    Ok(ToolResult::json(v))
}
#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    #[test]
    fn prep_for_workshop_is_a_tab_of_the_release_window_and_the_tools_keep_working() {
        let mut s = hp_app::testing::test_state();
        // The tab needs no saved map and no Garry's Mod.
        let r = ok(&mut s, "open_release_window", json!({ "tab": "workshop" }));
        assert_eq!(r["tab"], "workshop");
        assert!(s.runtime.content.release_open);
        assert_eq!(s.runtime.content.release_tab, Some("workshop"));
        s.runtime.content.release_open = false;
        s.runtime.content.release_tab = None;
        // The old name is the same call.
        let r = ok(&mut s, "show_workshop", json!({}));
        assert_eq!(r["renamed_to"], "open_release_window");
        assert!(s.runtime.content.release_open && s.runtime.content.release_tab == Some("workshop"));
        ok(&mut s, "show_workshop", json!({ "open": false }));
        assert!(!s.runtime.content.release_open);

        let dir = std::env::temp_dir().join(format!("hp_mcp_workshop_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("maps")).unwrap();
        let d = dir.display().to_string();
        err(&mut s, "workshop_audit", json!({ "target": "hl2", "mod_dir": d, "game_install_dir": d, "vmf_dirs": ["relative"] }));
        let r = ok(&mut s, "workshop_audit", json!({ "target": "hl2", "mod_dir": d, "game_install_dir": d, "vmf_dirs": [d] }));
        assert_eq!(r["left_out_files"], 0);
        assert_eq!(r["tick_suggestions"], 0);
        let t = ok(&mut s, "workshop_ticks", json!({}));
        assert_eq!(t["total"], 0);
        assert!(t["applied"].is_null());
        err(&mut s, "workshop_ticks", json!({ "apply": true }));
        let cl = dir.join("cl.json").display().to_string();
        let c = ok(&mut s, "workshop_checklist", json!({ "checklist_path": cl }));
        assert!(c["release_checklist"].is_null(), "no saved map: only the Workshop rules");
        s.doc.set_path(Some(dir.join("m.vmf")));
        let t = ok(&mut s, "workshop_ticks", json!({ "apply": true }));
        assert_eq!(t["applied"]["unticked"], 0);
        let c = ok(&mut s, "workshop_checklist", json!({ "checklist_path": cl }));
        if s.settings.game.is_gmod() {
            assert_eq!(c["release_checklist"]["gathering"], true);
            assert!(s.runtime.content.checklist_requested);
        }
        let c = ok(&mut s, "workshop_checklist", json!({ "checklist_path": cl, "include_release": false }));
        assert!(c["release_checklist"].is_null());
        assert!(ok(&mut s, "workshop_report", json!({}))["left_out_files"].is_number());
        let _ = std::fs::remove_dir_all(&dir);
    }
}