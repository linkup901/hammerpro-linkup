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
        shape and the items (read them in full with workshop_report). maps empty = whole campaign.",
        {
            "target": string("Target id (workshop_targets)."),
            "mod_dir": string("Mod folder (default: the active game configuration's game folder)."),
            "maps": strings("Map names to audit (default: every map in maps/ minus exclude).", 4096),
            "prefix": string("The mod's file prefix (default: guessed from the map names)."),
            "game_install_dir": string("The target game's install folder (default: found in the Steam libraries)."),
            "exclude": strings("Glob patterns of maps left out of a whole-campaign audit (default *_review*, *_rv_*, sst_*, *_test*).", 256),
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
        }, ["checklist_path"];
    show_workshop: Editor, "Show Prep for Workshop",
        "Opens (or closes with open false) the Prep for Workshop window: target picker, scope, report, decisions as \
        buttons, fixes with dry run, and the checklist.",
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

pub(crate) fn run_audit_into_session(opts: AuditOptions) -> R<Value> {
    let report = ws::run_audit(&opts)?;
    let (b, w, i) = report.counts();
    let summary = json!({
        "target": report.target, "scope": report.scope, "maps": report.maps.len(), "prefix": report.prefix,
        "blockers": b, "warnings": w, "info": i, "shape": report.shape.id(), "shape_why": report.shape_why,
        "shipped_files": report.shipped_files, "shipped_mb": report.shipped_bytes >> 20,
        "unused_files": report.unused_files, "unused_mb": report.unused_bytes >> 20,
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
    Ok(ToolResult::json(run_audit_into_session(opts)?))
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
        "unused_bytes": report.unused_bytes, "size_limit_mb": report.size_limit_mb, "stock_checked": report.stock_checked,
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

fn workshop_checklist(_state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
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
    Ok(ToolResult::json(json!({
        "checklist_path": path.display().to_string(), "runs": cl.runs, "entries": cl.entries, "decisions": cl.decisions,
        "per_map": cl.per_map(), "exported": exported,
    })))
}

fn show_workshop(_state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let open = a.opt_bool("open")?.unwrap_or(true);
    ws::session().show_window = open;
    Ok(ToolResult::json(json!({ "open": open })))
}