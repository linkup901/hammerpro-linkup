use std::path::{Path, PathBuf};

use hp_app::AppState;
use hp_mcp::protocol::ToolResult;
use serde_json::json;

use super::semantic::*;
use super::tools::{Args, Outcome, R, Worker};

const MAX_PATH: usize = 1024;
const MAX_EXTRA: usize = 64;
const MAX_NOTES: usize = 200;

domain! { "entity definitions";
    get_fgd_info: Read, "Entity definitions",
        "The FGD files loaded (the game's, the Hammer++ one when installed, then the extra files), the override, \
        how many classes they define (point and brush), @mapsize, material exclusions and auto visgroups, files \
        that could not be read and the problems found inside them.",
        { "notes": integer("Most problem notes returned (default 50).", 0, MAX_NOTES as i64) }, [];
    add_fgd: Editor, "Add an FGD file",
        "Add an extra FGD file (a gamemode's, Mapbase, a custom one) after the others and load the definitions \
        again. Saved in the settings: set confirm to true when the user asked for it.",
        {
            "path": string("Absolute path of the .fgd file."),
            "confirm": boolean("The user asked for this change of the settings."),
        }, ["path", "confirm"];
    remove_fgd: Editor, "Remove an FGD file",
        "Remove an extra FGD file from the settings and load the definitions again. Set confirm to true when the \
        user asked for it.",
        {
            "path": string("Path of the extra .fgd file, as get_fgd_info lists it."),
            "confirm": boolean("The user asked for this change of the settings."),
        }, ["path", "confirm"];
    reload_fgd: Editor, "Reload the entity definitions",
        "Read the FGD files again (after editing one). Files that change on disk are also reloaded on their own \
        within a few seconds.",
        {}, [];
    validate_fgd: Read, "Check an FGD file",
        "Parse an FGD file without loading it in the editor: the classes it defines, its @include files, and every \
        problem found (file:line: message). Runs on a worker thread.",
        {
            "path": string("Absolute path of the .fgd file."),
            "notes": integer("Most problem notes returned (default 100).", 0, MAX_NOTES as i64),
        }, ["path"];
    list_detected_fgds: Read, "New FGDs found",
        "The result of the new FGD detection (it runs in the background at start-up when the Checks and \
        automation task fgd_scan is on, or after rescan_fgds): whether a scan is running, the FGDs offered (new: \
        never seen or changed since seen; updated: in use and changed), each with its path, where it was found \
        (mod, search_path, game_bin, hammerplusplus, hammer_config, hammerplusplus_config, extra_game_dir, \
        steam_app, in_use), the entity classes it adds and overrides, its @include files, the includes and base \
        classes it misses and the include files Use adds first; whether the prompt is shown, how many FGDs and \
        folders were scanned, the ignored files found again and the record of FGDs seen for this game.",
        { "all_found": boolean("Also list every FGD found with its sources (default false).") }, [];
    use_detected_fgds: Editor, "Use detected FGDs",
        "Use detected FGDs (list_detected_fgds): add them to the game's FGD list, includes found elsewhere and \
        files defining their base classes first, record them as seen and reload the entity definitions live. \
        Updated FGDs already in use are only reloaded. Changes the settings: confirm: true when the user asked.",
        {
            "paths": strings("Paths of detected FGDs, as list_detected_fgds lists them.", MAX_EXTRA),
            "all": boolean("Use every FGD offered."),
            "confirm": boolean("The user asked for this change of the settings."),
        }, ["confirm"];
    ignore_detected_fgds: Editor, "Ignore detected FGDs",
        "Ignore this file: the detected FGDs are recorded as ignored and never offered again, even when they \
        change (rescan_fgds forget_ignored: true forgets them). Without paths, not_now: true closes the prompt \
        instead (the files are offered again at the next start). confirm: true when the user asked.",
        {
            "paths": strings("Paths of detected FGDs, as list_detected_fgds lists them.", MAX_EXTRA),
            "not_now": boolean("Not now: close the prompt (or take these paths out of it) without recording anything."),
            "confirm": boolean("The user asked for this."),
        }, ["confirm"];
    rescan_fgds: Editor, "Look for new FGDs",
        "Look for new or changed FGD files again in the background (the game's bin folders with \
        bin/hammerplusplus, the mod and its gameinfo.txt search paths, the extra game folders, the Steam AppID \
        mounts and the folders of the FGDs in Hammer's and Hammer++'s game configurations, which are only read). \
        Never blocks: list_detected_fgds shows the result when scanning is false; the prompt opens when \
        something is found. forget_ignored: true first forgets the ignored files of this game.",
        { "forget_ignored": boolean("Forget the ignored files of this game first.") }, [];
}

fn fgd_path(a: &Args<'_>, key: &str) -> R<PathBuf> {
    let raw = a.str(key, MAX_PATH)?.trim();
    if raw.chars().any(char::is_control) {
        return Err(format!("{key} holds control characters"));
    }
    let path = super::semantic::local_path(raw)?;
    if !path.is_absolute() {
        return Err(format!("{key} must be an absolute path"));
    }
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fgd")) {
        return Err(format!("{key} must name a .fgd file"));
    }
    Ok(path)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn paths_json(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|p| p.display().to_string()).collect()
}

fn get_fgd_info(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let notes = a.opt_u64("notes", 0, MAX_NOTES as u64)?.unwrap_or(50) as usize;
    let report = state.assets.fgd_report();
    let game = &state.settings.game;
    let classes = state.assets.fgd().map(|f| {
        json!({
            "total": f.len(),
            "point": f.point_classes().len(),
            "brush": f.solid_classes().len(),
        })
    });
    Ok(ToolResult::json(json!({
        "loading": report.loading,
        "files": paths_json(&report.files),
        "override": game.fgd_override.as_ref().map(|p| p.display().to_string()),
        "extra_files": paths_json(&game.extra_fgds),
        "classes": classes,
        "unreadable": report.warnings,
        "notes_total": report.notes.len(),
        "notes": report.notes.iter().take(notes).collect::<Vec<_>>(),
    })))
}

fn reload(state: &mut AppState) {
    state.assets.reload_fgd(&state.settings);
    state.settings_dirty = true;
}

fn add_fgd(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    if a.opt_bool("confirm")? != Some(true) {
        return Err(
            "adding an FGD file changes the settings: set confirm to true when the user asked for it".to_owned()
        );
    }
    let path = fgd_path(a, "path")?;
    if !path.is_file() {
        return Err(format!("no file {}", path.display()));
    }
    let extra = &mut state.settings.game.extra_fgds;
    if extra.iter().any(|p| same_file(p, &path)) {
        return Ok(ToolResult::json(json!({ "added": false, "note": "already in the list" })));
    }
    if extra.len() >= MAX_EXTRA {
        return Err(format!("at most {MAX_EXTRA} extra FGD files"));
    }
    extra.push(path.clone());
    reload(state);
    Ok(ToolResult::json(json!({
        "added": path.display().to_string(),
        "note": "Loading: get_fgd_info shows the result when loading is false.",
    })))
}

fn remove_fgd(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    if a.opt_bool("confirm")? != Some(true) {
        return Err(
            "removing an FGD file changes the settings: set confirm to true when the user asked for it".to_owned()
        );
    }
    let raw = a.str("path", MAX_PATH)?.trim();
    let path = PathBuf::from(raw);
    let extra = &mut state.settings.game.extra_fgds;
    let before = extra.len();
    extra.retain(|p| !(p == &path || same_file(p, &path)));
    if extra.len() == before {
        return Err(format!("{raw} is not an extra FGD file (get_fgd_info lists them)"));
    }
    reload(state);
    Ok(ToolResult::json(json!({ "removed": raw })))
}

fn reload_fgd(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    state.assets.reload_fgd(&state.settings);
    Ok(ToolResult::json(json!({ "reloading": true })))
}

fn validate_fgd(_state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let path = fgd_path(a, "path")?;
    let notes = a.opt_u64("notes", 0, MAX_NOTES as u64)?.unwrap_or(100) as usize;
    Ok(Worker::spawn("validate_fgd", move || {
        let fgd = match hp_fgd::Fgd::load(&path) {
            Ok(f) => f,
            Err(e) => return ToolResult::error(format!("validate_fgd: {e}")),
        };
        let mut all = fgd.warnings.clone();
        let resolved = fgd.resolve();
        all.extend(resolved.warnings.iter().cloned());
        ToolResult::json(json!({
            "file": path.display().to_string(),
            "classes": resolved.len(),
            "point_classes": resolved.point_classes().len(),
            "brush_classes": resolved.solid_classes().len(),
            "notes_total": all.len(),
            "notes": all.iter().take(notes).collect::<Vec<_>>(),
            "ok": all.is_empty(),
        }))
    }))
}

fn detected_paths(a: &Args<'_>) -> R<Vec<PathBuf>> {
    let Some(v) = a.get("paths") else { return Ok(Vec::new()) };
    let list = v.as_array().ok_or("paths must be a list of paths")?;
    if list.len() > MAX_EXTRA {
        return Err(format!("at most {MAX_EXTRA} paths"));
    }
    list.iter()
        .map(|p| {
            let s = p.as_str().ok_or("paths must be strings")?.trim();
            if s.is_empty() || s.len() > MAX_PATH || s.chars().any(char::is_control) {
                return Err("bad path in paths".to_owned());
            }
            Ok(PathBuf::from(s))
        })
        .collect()
}

fn list_detected_fgds(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    use hp_app::fgd_scan;
    let all_found = a.opt_bool("all_found")?.unwrap_or(false);
    fgd_scan::tick(state);
    let rt = &state.runtime.fgd_scan;
    let last = rt.last.as_ref();
    let game = last.map_or_else(|| state.settings.game.active_game().to_owned(), |l| l.game.clone());
    let record: Vec<_> = state
        .settings
        .game
        .fgd_scan
        .known
        .iter()
        .filter(|k| k.game.eq_ignore_ascii_case(&game))
        .map(|k| json!({ "path": k.path.display().to_string(), "ignored": k.ignored, "size": k.size, "hash": k.hash }))
        .collect();
    Ok(ToolResult::json(json!({
        "enabled": fgd_scan::enabled(state),
        "scanning": rt.scanning(),
        "scanned": last.is_some(),
        "game": game,
        "prompt_open": rt.prompt_open,
        "offered": last.map(|l| l.offered.clone()).unwrap_or_default(),
        "in_prompt": rt.offer.iter().map(|d| d.path.display().to_string()).collect::<Vec<_>>(),
        "ignored_found": last.map(|l| paths_json(&l.ignored)).unwrap_or_default(),
        "fgds_found": last.map_or(0, |l| l.found.len()),
        "folders": last.map_or(0, |l| l.folders),
        "millis": last.map_or(0, |l| l.millis),
        "found": if all_found {
            last.map(|l| l.found.iter().map(|(p, s)| json!({ "path": p.display().to_string(), "sources": s })).collect::<Vec<_>>())
        } else {
            None
        },
        "record": record,
    })))
}

fn use_detected_fgds(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    if a.opt_bool("confirm")? != Some(true) {
        return Err("using an FGD changes the settings: set confirm to true when the user asked for it".to_owned());
    }
    let mut paths = detected_paths(a)?;
    if a.opt_bool("all")? == Some(true) {
        let rt = &state.runtime.fgd_scan;
        let pool = if rt.offer.is_empty() { rt.last.as_ref().map(|l| l.offered.clone()).unwrap_or_default() } else { rt.offer.clone() };
        paths.extend(pool.into_iter().map(|d| d.path));
    }
    if paths.is_empty() {
        return Err("give paths (list_detected_fgds) or all: true".to_owned());
    }
    let report = hp_app::fgd_scan::use_fgds(state, &paths)?;
    Ok(ToolResult::json(json!({
        "added": paths_json(&report.added),
        "reloaded": paths_json(&report.reloaded),
        "extra_files": paths_json(&state.settings.game.extra_fgds),
        "note": "Loading: get_fgd_info shows the result when loading is false.",
    })))
}

fn ignore_detected_fgds(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    if a.opt_bool("confirm")? != Some(true) {
        return Err("set confirm to true when the user asked for it".to_owned());
    }
    let paths = detected_paths(a)?;
    if a.opt_bool("not_now")? == Some(true) {
        let n = hp_app::fgd_scan::not_now(state, &paths)?;
        return Ok(ToolResult::json(json!({ "not_now": n, "prompt_open": state.runtime.fgd_scan.prompt_open })));
    }
    if paths.is_empty() {
        return Err("give paths (list_detected_fgds), or not_now: true to close the prompt".to_owned());
    }
    let n = hp_app::fgd_scan::ignore_fgds(state, &paths)?;
    Ok(ToolResult::json(json!({ "ignored": n, "prompt_open": state.runtime.fgd_scan.prompt_open })))
}

fn rescan_fgds(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let forgot = if a.opt_bool("forget_ignored")? == Some(true) { hp_app::fgd_scan::unignore(state) } else { 0 };
    state.runtime.fgd_scan.rescan = true;
    hp_app::fgd_scan::tick(state);
    Ok(ToolResult::json(json!({
        "scanning": state.runtime.fgd_scan.scanning(),
        "forgot_ignored": forgot,
        "note": "Runs in the background: list_detected_fgds shows the result when scanning is false.",
    })))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    #[test]
    fn fgd_files() {
        let mut s = hp_app::testing::test_state();
        let dir = std::env::temp_dir().join(format!("hp_mcp_fgd_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("custom.fgd");
        std::fs::write(&file, "@PointClass = my_entity : \"Mine\" [ health(integer) : \"Health\" : 10 ]\n@Broken")
            .unwrap();
        let path = file.display().to_string();
        let info = ok(&mut s, "get_fgd_info", json!({}));
        assert!(info["extra_files"].as_array().unwrap().is_empty());
        err(&mut s, "add_fgd", json!({ "path": path, "confirm": false }));
        err(&mut s, "add_fgd", json!({ "path": "custom.fgd", "confirm": true }));
        err(&mut s, "add_fgd", json!({ "path": dir.join("a.txt").display().to_string(), "confirm": true }));
        err(&mut s, "add_fgd", json!({ "path": dir.join("missing.fgd").display().to_string(), "confirm": true }));
        ok(&mut s, "add_fgd", json!({ "path": path, "confirm": true }));
        assert_eq!(s.settings.game.extra_fgds.len(), 1);
        assert_eq!(ok(&mut s, "add_fgd", json!({ "path": path, "confirm": true }))["added"], false);
        let v = ok(&mut s, "validate_fgd", json!({ "path": path }));
        assert_eq!(v["classes"], 1);
        assert_eq!(v["ok"], false, "the broken line is reported: {v}");
        ok(&mut s, "reload_fgd", json!({}));
        err(&mut s, "remove_fgd", json!({ "path": "C:/nothing.fgd", "confirm": true }));
        ok(&mut s, "remove_fgd", json!({ "path": path, "confirm": true }));
        assert!(s.settings.game.extra_fgds.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detected_fgds() {
        use hp_app::fgd_scan;
        let mut s = hp_app::testing::test_state();
        let dir = std::env::temp_dir().join(format!("hp_mcp_fgdscan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("gameinfo.txt"), "GameInfo { game \"T\" }").unwrap();
        std::fs::write(dir.join("a.fgd"), "@PointClass = a_ent : \"A\" []\n").unwrap();
        std::fs::write(dir.join("bin").join("b.fgd"), "@include \"gone.fgd\"\n@PointClass = b_ent : \"B\" []\n").unwrap();
        let input = fgd_scan::ScanInput { game: "mod:t".into(), game_dir: Some(dir.clone()), ..Default::default() };
        fgd_scan::start_with(&mut s, move || fgd_scan::scan(&input));
        assert!(fgd_scan::wait(&mut s, std::time::Duration::from_secs(20)));
        let v = ok(&mut s, "list_detected_fgds", json!({ "all_found": true }));
        assert_eq!(v["offered"].as_array().unwrap().len(), 2, "{v}");
        assert_eq!(v["prompt_open"], true);
        assert_eq!(v["offered"][1]["missing_includes"][0], "gone.fgd");
        assert_eq!(v["offered"][0]["sources"][0], "mod");
        let a = dir.join("a.fgd").display().to_string();
        let b = dir.join("bin").join("b.fgd").display().to_string();
        err(&mut s, "use_detected_fgds", json!({ "paths": [a], "confirm": false }));
        err(&mut s, "use_detected_fgds", json!({ "paths": ["C:/none.fgd"], "confirm": true }));
        let u = ok(&mut s, "use_detected_fgds", json!({ "paths": [a], "confirm": true }));
        assert_eq!(u["added"][0], a);
        assert_eq!(s.settings.game.extra_fgds.len(), 1);
        ok(&mut s, "ignore_detected_fgds", json!({ "paths": [b], "confirm": true }));
        let v = ok(&mut s, "list_detected_fgds", json!({}));
        assert_eq!(v["prompt_open"], false);
        assert_eq!(v["record"].as_array().unwrap().len(), 2);
        ok(&mut s, "ignore_detected_fgds", json!({ "not_now": true, "confirm": true }));
        err(&mut s, "ignore_detected_fgds", json!({ "confirm": true }));
        ok(&mut s, "rescan_fgds", json!({ "forget_ignored": true }));
        assert!(fgd_scan::wait(&mut s, std::time::Duration::from_secs(60)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
