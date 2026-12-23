//! CSEET: MCP tools of the mod profiles (hp_app::mod_profiles): list, switch, add (from a folder, a
//! gameinfo.txt, Hammer++ / Hammer, a profile file), change, remove, the FGD set and main FGD, the health page
//! and its fixes, the start-up mod finder and its prompt, the map's profile and export / import.

use std::path::{Path, PathBuf};

use hp_app::AppState;
use hp_app::mod_profiles::{self as mp, ModProfile, discover, fgdset, gameinfo, hammer, health, portable};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, R};

const MAX_ID: usize = 128;
const MAX_PATH: usize = 1024;
const MAX_PATHS: usize = 64;
const ANSWERS: &[&str] = &["set_up", "not_now", "ignore"];

domain! { "mod profiles";
    list_mod_profiles: Read, "List the mod profiles",
        "Every mod profile (one per Source mod or game: game folder, base game, FGDs, mounts, compilers, \
        presets, per-mod Checks and automation, map folders, exe, launch args, recent maps), the active one, \
        whether the old single Settings > Game configuration was converted (migrated) and the ignored folders.",
        {}, [];
    get_mod_profile: Read, "One mod profile",
        "Everything a mod profile holds (default: the active one). The active profile is read from the live \
        settings.",
        { "id": string("Profile id or name (list_mod_profiles).") }, [];
    switch_mod_profile: Editor, "Switch mod",
        "Make another profile active, like the mod dropdown of the title bar: the live game, FGDs, content \
        mounts, compilers, presets and Checks and automation are swapped (the profile left keeps its own) and \
        the content and entity definitions reload without a restart.",
        { "id": string("Profile id or name.") }, ["id"];
    read_gameinfo: Read, "Read a gameinfo.txt",
        "Read a mod's gameinfo.txt fully (a folder or the file): game, title, SteamAppId and the base game, every \
        SearchPaths line resolved (|gameinfo_path|, |all_source_engine_paths|, absolute, VPK, wildcard) with \
        whether it exists, the folders mounted, missing VPKs and folders, BSP version, static prop lump, limits \
        and the game exe. Read only.",
        { "path": string("Mod folder or its gameinfo.txt.") }, ["path"];
    analyse_mod: Read, "Preview a mod's profile",
        "Build the profile a folder would get without adding it: gameinfo (read_gameinfo), the FGD set in order \
        (base game first, mod overrides last) with class clashes, duplicates and missing @include files, the \
        Hammer++ / Hammer configuration of the same folder, compilers, map folders and exe.",
        { "path": string("Mod folder or its gameinfo.txt.") }, ["path"];
    add_mod_profile: Editor, "Add a mod",
        "Add a profile for a mod folder or gameinfo.txt (like dropping it on the window or File > Add mod). \
        show_confirmation: true opens the one-screen confirmation instead (confirm_add_mod answers it). \
        generate_main_fgd (default true) writes a new include-only main FGD in the profile's folder under the \
        settings folder (an existing file is never overwritten). Changes the settings: confirm: true when the \
        user asked.",
        {
            "path": string("Mod folder or its gameinfo.txt."),
            "name": string("Profile name (default: the game name of gameinfo.txt)."),
            "generate_main_fgd": boolean("Write an include-only main FGD (default true)."),
            "activate": boolean("Switch to it (default true)."),
            "show_confirmation": boolean("Open the confirmation screen instead of adding it."),
            "confirm": boolean("The user asked for this change of the settings."),
        }, ["path"];
    confirm_add_mod: Editor, "Answer the Add mod confirmation",
        "Answer the one-screen Add mod confirmation (opened by a drop, File > Add mod, Set up or \
        add_mod_profile show_confirmation): add: true adds it (and switches to it unless activate is false), \
        add: false cancels. Without add it returns what the confirmation shows.",
        {
            "add": boolean("Add the profile (false cancels)."),
            "generate_main_fgd": boolean("Write an include-only main FGD (default: as shown)."),
            "activate": boolean("Switch to it (default true)."),
        }, [];
    update_mod_profile: Editor, "Change a mod profile",
        "Change fields of a profile (others stay). Paths are absolute. For the active profile the live settings \
        change too and the content / FGDs reload. confirm: true when the user asked.",
        {
            "id": string("Profile id or name (default the active one)."),
            "name": string("New name."),
            "game_dir": string("Folder with gameinfo.txt."),
            "fgds": strings("FGDs in load order (base first, overrides last).", MAX_PATHS),
            "main_fgd": string("Main FGD loaded alone (empty string: none)."),
            "extra_game_dirs": strings("Extra content folders.", MAX_PATHS),
            "mount_app_ids": { "type": "array", "items": { "type": "integer", "minimum": 1, "maximum": 99999999 }, "maxItems": 64, "description": "Steam AppIDs mounted." },
            "map_dirs": strings("Map source folders (the first is the default).", MAX_PATHS),
            "bsp_dir": string("Where compiled maps go (empty: <game>/maps)."),
            "game_exe": string("Game exe (empty: none)."),
            "launch_args": string("Launch arguments."),
            "compiler": string("Compiler id (list_compilers)."),
            "new_maps_ignore": strings("The maps the new maps indicator leaves out for this mod (glob patterns; replaces mods.new_maps_ignore for it).", MAX_PATHS),
            "new_maps_ignore_default": boolean("true: back to the patterns of mods.new_maps_ignore."),
            "confirm": boolean("The user asked for this change."),
        }, ["confirm"];
    remove_mod_profile: Editor, "Remove a mod profile",
        "Remove a profile (not the active one). Files are not touched. confirm: true when the user asked.",
        { "id": string("Profile id or name."), "confirm": boolean("The user asked for this.") }, ["id", "confirm"];
    import_hammer_configs: Editor, "Import from Hammer++ / Hammer",
        "Read bin\\hammerplusplus\\hammerplusplus_gameconfig.txt and bin\\GameConfig.txt of every installed \
        Source game (they are never written) and turn each configuration into a profile: game folder, GameData \
        FGDs in order, compilers, map and BSP folders, game exe. Folders that already have a profile are \
        skipped. dry_run: true only lists them; else confirm: true when the user asked.",
        {
            "dry_run": boolean("Only list what would be imported."),
            "names": strings("Only these configuration names.", MAX_PATHS),
            "confirm": boolean("The user asked for this change of the settings."),
        }, [];
    build_mod_fgds: Editor, "Automatic FGD setup",
        "Find the FGDs of a profile's mod and base game, order them (base first, mod additions, then files that \
        redefine base classes), report class clashes (which file wins), duplicates and missing @include files. \
        apply: true sets the list on the profile; write_main_fgd: true also writes a new include-only main FGD \
        (never overwrites). compare_with: an existing main FGD to compare with (read only).",
        {
            "id": string("Profile id (default the active one)."),
            "apply": boolean("Set the FGD list on the profile (needs confirm)."),
            "write_main_fgd": boolean("Write and set a main FGD (needs confirm)."),
            "compare_with": string("An existing include-only FGD to compare the set with."),
            "confirm": boolean("The user asked for this change."),
        }, [];
    mod_health: Read, "Mod health",
        "The mod health page of a profile: gameinfo status, FGDs (missing files and includes, clashes, main \
        FGD), missing content (VPKs, folders, mounts), compilers found, static prop lump version, exe and map \
        folders. Each problem has an id, a level and a fix (fix_mod_problem).",
        { "id": string("Profile id (default the active one)."), "open": boolean("Also open the health page.") }, [];
    fix_mod_problem: Editor, "Fix a mod problem",
        "Run a fix of the health page: pick_game_dir (path), rebuild_fgds, generate_main_fgd, \
        use_stock_compilers, use_base_exe, remove_missing_mounts, remove_missing_map_dirs, open_gameinfo (shows \
        it; gameinfo.txt is never changed). confirm: true when the user asked.",
        {
            "id": string("Profile id (default the active one)."),
            "fix": choice("The fix.", &["pick_game_dir", "rebuild_fgds", "generate_main_fgd", "use_stock_compilers", "use_base_exe", "remove_missing_mounts", "remove_missing_map_dirs", "open_gameinfo"]),
            "path": string("For pick_game_dir: the mod folder."),
            "confirm": boolean("The user asked for this."),
        }, ["fix", "confirm"];
    find_mods: Editor, "Find mods on this PC",
        "Look for mods without a profile (\"Find mods on this PC\"): steamapps\\sourcemods, the Steam library \
        game folders, folders used before and Hammer configurations, for gameinfo.txt without a profile. \
        Nothing is looked for at start-up unless the setting mods.auto_find_at_startup is on (off by default; \
        get_settings / set_setting, with the Checks and automation task mod_scan). rescan: true starts a scan \
        in the background that only lists (no prompt); wait_secs waits for it. Test copies of mods that have a \
        profile (same game and SteamAppId with search paths into the profile's folder, or the same \
        gameinfo.txt) and folders under the mods.ignore_paths patterns are never offered: hidden_count says \
        how many, include_test_copies lists them with the reason. Returns the mods found, the ones the \
        start-up prompt offers and the mod of the map just opened (map_prompt).",
        {
            "rescan": boolean("Start a new scan."),
            "wait_secs": integer("Seconds to wait for a running scan (0-60).", 0, 60),
            "include_test_copies": boolean("Also list the hidden test copies and ignored folders."),
        }, [];
    answer_mod_prompt: Editor, "Answer a mod prompt",
        "Answer \"This map is in mod <name>. Set it up?\" (asked once when a map of a mod without a profile is \
        opened), \"New mod found\" (the start-up scan, when it is on) or a mod find_mods lists: set_up (builds \
        the profile and opens the confirmation: confirm_add_mod), not_now (without path for every mod offered) \
        or ignore (\"Never for this folder\": never offered again, kept in the settings).",
        {
            "path": string("The mod folder offered (find_mods)."),
            "answer": choice("The answer.", ANSWERS),
        }, ["answer"];
    list_new_maps: Read, "New maps of the mod profiles",
        "The quiet new maps indicator: per mod profile, the VMFs in its map folders (map_dirs and \
        <game folder>\\mapsrc) not seen before. Seen maps are kept per profile in the app data folder; the \
        first look at a folder counts everything in it as seen. Review copies, compile folders, autosaves and \
        backups are left out (mods.new_maps_ignore, or a profile's own new_maps_ignore: update_mod_profile). \
        Switches: mods.new_maps, mods.new_maps_toast (get_settings / set_setting). Looks at the folders now.",
        { "id": string("Only this profile (id or name).") }, [];
    mark_maps_seen: Editor, "Mark new maps as seen",
        "Mark the new maps of a mod profile as seen: the given paths, or all of them without paths. Only \
        the profile's seen list in the app data folder changes.",
        {
            "id": string("Profile id (default the active one)."),
            "paths": strings("VMFs to mark (default: every new map of the profile).", MAX_PATHS),
        }, [];
    pick_mod_for_map: Read, "Which profile a map belongs to",
        "The profile a VMF selects: the id kept with the map, else the profile whose map, maps or game folder \
        holds it (deepest folder wins); ambiguous lists the candidates. Also the pending question, if any.",
        { "path": string("VMF path (default the open map).") }, [];
    choose_mod_for_map: Editor, "Choose the map's profile",
        "Keep a profile with the open map (its sidecar) and switch to it; answers the \"Which mod is this map \
        for?\" question.",
        { "id": string("Profile id."), "never_ask": boolean("Don't ask again for ambiguous maps.") }, ["id"];
    export_mod_profile: Editor, "Export a mod profile",
        "Write a profile to a file (TOML) with paths relative to the mod folder ($mod), a Steam library \
        ($steam), %APPDATA% ($appdata) or the user folder ($home) so it works on another PC. Never overwrites \
        unless overwrite.",
        {
            "id": string("Profile id (default the active one)."),
            "path": string("Output file (.cseetmod)."),
            "overwrite": boolean("Replace an existing file."),
        }, ["path"];
    import_mod_profile: Editor, "Import a mod profile",
        "Read a profile file and resolve its paths on this PC (Steam libraries, %APPDATA%, the user folder; \
        mod_dir overrides the mod folder). confirm: true when the user asked.",
        {
            "path": string("Profile file."),
            "mod_dir": string("Where the mod folder is on this PC."),
            "activate": boolean("Switch to it."),
            "confirm": boolean("The user asked for this change of the settings."),
        }, ["path", "confirm"];
}

fn p_arg(a: &Args<'_>, key: &str) -> R<Option<PathBuf>> {
    match a.opt_str(key, MAX_PATH)? {
        Some(s) if !s.trim().is_empty() => local_path(s).map(Some),
        _ => Ok(None),
    }
}

fn paths_arg(a: &Args<'_>, key: &str) -> R<Option<Vec<PathBuf>>> {
    if a.get(key).is_none() {
        return Ok(None);
    }
    a.strings(key, MAX_PATHS)?.iter().map(|s| local_path(s)).collect::<R<Vec<_>>>().map(Some)
}

fn confirmed(a: &Args<'_>) -> R<()> {
    if a.opt_bool("confirm")? == Some(true) {
        Ok(())
    } else {
        Err("this changes the settings: set confirm to true when the user asked for it".to_owned())
    }
}

fn s(p: &Path) -> String {
    p.display().to_string()
}

fn profile_id(state: &AppState, a: &Args<'_>) -> R<String> {
    let id = a.opt_str("id", MAX_ID)?.map(str::trim).filter(|i| !i.is_empty()).map(str::to_owned);
    let id = id.unwrap_or_else(|| state.settings.mod_profiles.active.clone());
    state
        .settings
        .mod_profiles
        .find(&id)
        .map(|p| p.id.clone())
        .ok_or_else(|| format!("no mod profile {id} (list_mod_profiles gives the ids)"))
}

fn profile(state: &mut AppState, id: &str) -> ModProfile {
    mp::sync_active(&mut state.settings);
    state.settings.mod_profiles.find(id).cloned().unwrap_or_default()
}

fn profile_json(p: &ModProfile, active: bool) -> Value {
    json!({
        "id": p.id,
        "name": p.name,
        "active": active,
        "source": p.source.id(),
        "game_dir": s(&p.game_dir),
        "game_id": p.game_id,
        "base_app_id": p.base_app_id,
        "base_game": p.base_game,
        "base_root": p.base_root.as_deref().map(s),
        "fgds": p.fgds.iter().map(|f| s(f)).collect::<Vec<_>>(),
        "main_fgd": p.main_fgd.as_deref().map(s),
        "extra_game_dirs": p.extra_game_dirs.iter().map(|f| s(f)).collect::<Vec<_>>(),
        "mount_app_ids": p.mount_app_ids,
        "compilers": p.compilers.iter().map(|c| json!({ "id": c.id, "name": c.name, "steps": c.steps.iter().map(|x| json!({ "kind": x.kind.key(), "exe": x.exe })).collect::<Vec<_>>() })).collect::<Vec<_>>(),
        "compiler": p.compiler,
        "named_presets": p.named_presets.iter().map(|n| n.name.clone()).collect::<Vec<_>>(),
        "named_preset": p.named_preset,
        "automation_overrides": serde_json::to_value(&p.automation).unwrap_or(Value::Null),
        "map_dirs": p.map_dirs.iter().map(|f| s(f)).collect::<Vec<_>>(),
        "bsp_dir": s(&p.maps_dir()),
        "game_exe": p.game_exe.as_deref().map(s),
        "launch_args": p.launch_args,
        "recent_maps": p.recent_maps.iter().map(|f| s(f)).collect::<Vec<_>>(),
        "hammer_config": p.hammer_config,
        "unresolved": p.unresolved,
        "new_maps_ignore": p.new_maps_ignore,
    })
}

fn list_mod_profiles(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    mp::sync_active(&mut state.settings);
    let ps = &state.settings.mod_profiles;
    let list: Vec<Value> = ps.profiles.iter().map(|p| profile_json(p, p.id == ps.active)).collect();
    Ok(ToolResult::json(json!({
        "count": list.len(),
        "active": ps.active,
        "migrated": ps.migrated,
        "ignored": ps.ignored.iter().map(|p| s(p)).collect::<Vec<_>>(),
        "never_ask": ps.never_ask,
        "profiles": list,
    })))
}

fn get_mod_profile(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = profile_id(state, a)?;
    let p = profile(state, &id);
    let active = id == state.settings.mod_profiles.active;
    Ok(ToolResult::json(profile_json(&p, active)))
}

fn switch_mod_profile(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = a.str("id", MAX_ID)?.to_owned();
    let changed = mp::switch(state, &id)?;
    Ok(ToolResult::json(json!({
        "active": state.settings.mod_profiles.active,
        "changed": changed,
        "game": state.settings.game.game,
        "note": "Content and entity definitions reload in the background (get_fgd_info shows when loaded).",
    })))
}

fn gameinfo_json(gi: &gameinfo::GameInfoReport) -> Value {
    serde_json::to_value(gi).unwrap_or(Value::Null)
}

fn read_gameinfo(_state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let path = local_path(a.str("path", MAX_PATH)?)?;
    let dir = gameinfo::game_dir_of(&path).ok_or_else(|| format!("no gameinfo.txt in {}", path.display()))?;
    let gi = gameinfo::read(&dir, &hp_fs::detect_steam_libraries());
    Ok(ToolResult::json(gameinfo_json(&gi)))
}

fn configs() -> (Vec<PathBuf>, Vec<hammer::HammerConfig>) {
    let libraries = hp_fs::detect_steam_libraries();
    let configs = hammer::read_all(&hammer::engine_roots(&libraries));
    (libraries, configs)
}

fn analysis_json(an: &discover::Analysis) -> Value {
    json!({
        "profile": profile_json(&an.profile, false),
        "gameinfo": gameinfo_json(&an.gameinfo),
        "fgd_set": serde_json::to_value(&an.fgds).unwrap_or(Value::Null),
        "hammer_config": an.hammer_config.as_ref().map(|c| json!({ "name": c.name, "file": s(&c.file), "plusplus": c.plusplus })),
    })
}

fn analyse_mod(_state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let path = local_path(a.str("path", MAX_PATH)?)?;
    let (libraries, configs) = configs();
    let an = discover::analyse(&path, &libraries, &configs)?;
    Ok(ToolResult::json(analysis_json(&an)))
}

fn add_mod_profile(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let path = local_path(a.str("path", MAX_PATH)?)?;
    if a.opt_bool("show_confirmation")? == Some(true) {
        discover::request_add(state, &path, mp::ProfileSource::Added)?;
        if let Some(g) = a.opt_bool("generate_main_fgd")? {
            state.runtime.mod_profiles.confirm_main_fgd = g;
        }
        let an = state.runtime.mod_profiles.confirm.as_deref().map(analysis_json);
        return Ok(ToolResult::json(json!({ "confirmation_open": true, "shows": an })));
    }
    confirmed(a)?;
    let (libraries, configs) = configs();
    let mut an = discover::analyse(&path, &libraries, &configs)?;
    if let Some(existing) = state.settings.mod_profiles.by_game_dir(&an.profile.game_dir) {
        return Err(format!("{} already has the profile {}", an.profile.game_dir.display(), existing.id));
    }
    if let Some(n) = a.opt_str("name", mp::MAX_NAME)?.filter(|n| !n.trim().is_empty()) {
        an.profile.name = n.trim().to_owned();
    }
    an.profile.source = mp::ProfileSource::Added;
    an.profile.id = state.settings.mod_profiles.unique_id(&an.profile.name);
    let mut main = None;
    if a.opt_bool("generate_main_fgd")?.unwrap_or(true) && !an.fgds.files.is_empty() {
        main = Some(discover::generate_main_fgd(&mut an.profile, &an.fgds, &discover::profiles_dir())?);
    }
    let activate = a.opt_bool("activate")?.unwrap_or(true);
    let id = mp::add_profile(state, an.profile, activate)?;
    Ok(ToolResult::json(json!({
        "id": id,
        "active": state.settings.mod_profiles.active,
        "main_fgd": main.as_ref().map(|m| json!({ "path": s(&m.0), "written": m.1 })),
        "fgds": an.fgds.files.len(),
        "warnings": an.gameinfo.warnings,
    })))
}

fn confirm_add_mod(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    if state.runtime.mod_profiles.confirm.is_none() {
        return Err("no Add mod confirmation is open".to_owned());
    }
    if let Some(g) = a.opt_bool("generate_main_fgd")? {
        state.runtime.mod_profiles.confirm_main_fgd = g;
    }
    match a.opt_bool("add")? {
        None => {
            let an = state.runtime.mod_profiles.confirm.as_deref().map(analysis_json);
            Ok(ToolResult::json(json!({ "shows": an, "generate_main_fgd": state.runtime.mod_profiles.confirm_main_fgd })))
        }
        Some(false) => {
            state.runtime.mod_profiles.confirm = None;
            Ok(ToolResult::json(json!({ "cancelled": true })))
        }
        Some(true) => {
            let id = discover::confirm_add(state, a.opt_bool("activate")?.unwrap_or(true))?;
            Ok(ToolResult::json(json!({ "id": id, "active": state.settings.mod_profiles.active })))
        }
    }
}

/// After a change of the active profile: apply it to the live settings and reload.
fn reapply_if_active(state: &mut AppState, id: &str) {
    if !id.eq_ignore_ascii_case(&state.settings.mod_profiles.active) {
        return;
    }
    if let Some(p) = state.settings.mod_profiles.find(id).cloned() {
        mp::apply(&mut state.settings, &p);
        state.assets.remount(&state.settings);
        state.assets.reload_fgd(&state.settings);
    }
}

fn update_mod_profile(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    confirmed(a)?;
    let id = profile_id(state, a)?;
    mp::sync_active(&mut state.settings);
    let name = a.opt_str("name", mp::MAX_NAME)?.map(|n| n.trim().to_owned());
    let game_dir = p_arg(a, "game_dir")?;
    let fgds = paths_arg(a, "fgds")?;
    let main = a.opt_str("main_fgd", MAX_PATH)?.map(|m| if m.trim().is_empty() { Ok(None) } else { local_path(m).map(Some) }).transpose()?;
    let extra = paths_arg(a, "extra_game_dirs")?;
    let maps = paths_arg(a, "map_dirs")?;
    let bsp = a.opt_str("bsp_dir", MAX_PATH)?.map(|m| if m.trim().is_empty() { Ok(None) } else { local_path(m).map(Some) }).transpose()?;
    let exe = a.opt_str("game_exe", MAX_PATH)?.map(|m| if m.trim().is_empty() { Ok(None) } else { local_path(m).map(Some) }).transpose()?;
    let args = a.opt_str("launch_args", 2048)?.map(str::to_owned);
    let compiler = a.opt_str("compiler", MAX_ID)?.map(str::to_owned);
    let new_maps_default = a.opt_bool("new_maps_ignore_default")? == Some(true);
    let new_maps_ignore: Option<Vec<String>> = match a.get("new_maps_ignore") {
        Some(_) => Some(a.strings("new_maps_ignore", MAX_PATHS)?.iter().map(|p| p.to_string()).collect()),
        None => None,
    };
    let apps: Option<Vec<u32>> = match a.get("mount_app_ids") {
        Some(v) => Some(
            v.as_array()
                .ok_or("mount_app_ids must be a list")?
                .iter()
                .map(|x| x.as_u64().filter(|n| *n > 0 && *n <= 99_999_999).map(|n| n as u32).ok_or("bad AppID"))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        None => None,
    };
    if let Some(d) = &game_dir
        && gameinfo::game_dir_of(d).is_none()
    {
        return Err(format!("no gameinfo.txt in {}", d.display()));
    }
    let p = state.settings.mod_profiles.find_mut(&id).ok_or("profile vanished")?;
    let mut changed = Vec::new();
    if let Some(n) = name.filter(|n| !n.is_empty()) {
        p.name = n;
        changed.push("name");
    }
    if let Some(d) = game_dir {
        p.game_dir = gameinfo::game_dir_of(&d).unwrap_or(d);
        p.game_id = mp::game_id_for(p);
        changed.push("game_dir");
    }
    if let Some(v) = fgds {
        p.fgds = v;
        changed.push("fgds");
    }
    if let Some(v) = main {
        p.main_fgd = v;
        changed.push("main_fgd");
    }
    if let Some(v) = extra {
        p.extra_game_dirs = v;
        changed.push("extra_game_dirs");
    }
    if let Some(v) = apps {
        p.mount_app_ids = v;
        changed.push("mount_app_ids");
    }
    if let Some(v) = maps {
        p.map_dirs = v;
        changed.push("map_dirs");
    }
    if let Some(v) = bsp {
        p.bsp_dir = v;
        changed.push("bsp_dir");
    }
    if let Some(v) = exe {
        p.game_exe = v;
        changed.push("game_exe");
    }
    if let Some(v) = args {
        p.launch_args = v;
        changed.push("launch_args");
    }
    if let Some(v) = compiler {
        p.compiler = v;
        changed.push("compiler");
    }
    if new_maps_default {
        p.new_maps_ignore = None;
        changed.push("new_maps_ignore");
    } else if let Some(v) = new_maps_ignore {
        p.new_maps_ignore = Some(v);
        changed.push("new_maps_ignore");
    }
    state.settings_dirty = true;
    reapply_if_active(state, &id);
    Ok(ToolResult::json(json!({ "id": id, "changed": changed })))
}

fn remove_mod_profile(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    confirmed(a)?;
    let id = a.str("id", MAX_ID)?;
    let p = mp::remove_profile(&mut state.settings, id)?;
    state.settings_dirty = true;
    Ok(ToolResult::json(json!({ "removed": p.id, "note": "No file was touched." })))
}

fn import_hammer_configs(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    if !dry {
        confirmed(a)?;
    }
    let names = if a.get("names").is_some() { a.strings("names", MAX_PATHS)? } else { Vec::new() };
    let (_libraries, configs) = configs();
    let mut out = Vec::new();
    let mut added = 0;
    for c in &configs {
        if !names.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(&c.name)) {
            continue;
        }
        let exists = state.settings.mod_profiles.by_game_dir(&c.game_dir).map(|p| p.id.clone());
        let p = hammer::profile_of(c);
        let mut entry = json!({
            "name": c.name, "file": s(&c.file), "plusplus": c.plusplus, "game_dir": s(&c.game_dir),
            "game_dir_found": c.game_dir.join("gameinfo.txt").is_file(),
            "fgds": c.fgds.iter().map(|f| s(f)).collect::<Vec<_>>(), "exe": c.game_exe.as_deref().map(s),
            "compilers": [c.bsp.as_deref().map(s), c.vis.as_deref().map(s), c.light.as_deref().map(s)],
            "map_dir": c.map_dir.as_deref().map(s), "bsp_dir": c.bsp_dir.as_deref().map(s),
            "existing_profile": exists,
        });
        if !dry && exists.is_none() {
            let id = state.settings.mod_profiles.add(p)?;
            entry["added"] = json!(id);
            added += 1;
        }
        out.push(entry);
    }
    if added > 0 {
        state.settings_dirty = true;
    }
    Ok(ToolResult::json(json!({ "dry_run": dry, "configurations": out, "added": added })))
}

fn build_mod_fgds(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = profile_id(state, a)?;
    let p = profile(state, &id);
    let libraries = hp_fs::detect_steam_libraries();
    let gi = gameinfo::read(&p.game_dir, &libraries);
    let configs = hammer::read_all(&hammer::engine_roots(&libraries));
    let config_fgds = configs.iter().find(|c| mp::path_key(&c.game_dir) == mp::path_key(&p.game_dir)).map(|c| c.fgds.clone()).unwrap_or_else(|| p.fgds.clone());
    let mut input = fgdset::SetInput::from_gameinfo(&gi, config_fgds);
    input.skip = p.main_fgd.iter().cloned().collect();
    let set = fgdset::build(&input);
    let compare = match p_arg(a, "compare_with")? {
        Some(f) => {
            let text = std::fs::read(&f).map_err(|e| format!("{}: {e}", f.display()))?;
            Some(fgdset::compare(&String::from_utf8_lossy(&text), &set))
        }
        None => None,
    };
    let apply = a.opt_bool("apply")? == Some(true);
    let write = a.opt_bool("write_main_fgd")? == Some(true);
    let mut main = None;
    if apply || write {
        confirmed(a)?;
        let mut q = p.clone();
        q.fgds = set.paths();
        if write {
            main = Some(discover::generate_main_fgd(&mut q, &set, &discover::profiles_dir())?);
        }
        if let Some(t) = state.settings.mod_profiles.find_mut(&id) {
            t.fgds = q.fgds;
            t.main_fgd = q.main_fgd;
        }
        state.settings_dirty = true;
        reapply_if_active(state, &id);
    }
    Ok(ToolResult::json(json!({
        "id": id,
        "set": set,
        "main_fgd_text": fgdset::main_fgd_text(&p.name, &set),
        "main_fgd": main.as_ref().map(|m| json!({ "path": s(&m.0), "written": m.1 })),
        "compare": compare,
        "applied": apply || write,
    })))
}

fn mod_health(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = profile_id(state, a)?;
    let p = profile(state, &id);
    let r = health::check(&p, &hp_fs::detect_steam_libraries());
    if a.opt_bool("open")? == Some(true) {
        state.runtime.mod_profiles.health_open = Some(id.clone());
    }
    Ok(ToolResult::json(json!({
        "id": id,
        "worst": r.worst(),
        "gameinfo_ok": r.gameinfo_ok,
        "fgds": r.fgds.iter().map(|f| json!({ "path": s(f), "found": f.is_file() })).collect::<Vec<_>>(),
        "main_fgd": r.main_fgd.as_deref().map(|m| json!({ "path": s(m), "found": m.is_file() })),
        "compilers": r.compilers.iter().map(|(n, ok)| json!({ "name": n, "found": ok })).collect::<Vec<_>>(),
        "static_props": r.static_props,
        "expected_static_props": r.expected_static_props,
        "missing_vpks": r.gameinfo.missing_vpks.iter().map(|f| s(f)).collect::<Vec<_>>(),
        "missing_folders": r.gameinfo.missing_folders.iter().map(|f| s(f)).collect::<Vec<_>>(),
        "problems": r.problems.iter().map(|x| json!({ "id": x.id, "level": x.level, "text": x.text, "fix": x.fix.id() })).collect::<Vec<_>>(),
    })))
}

fn fix_mod_problem(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    confirmed(a)?;
    let id = profile_id(state, a)?;
    let kind = health::FixKind::from_id(&a.opt_enum("fix", &health::FixKind::ALL.map(|f| f.id()))?.unwrap_or_default()).ok_or("unknown fix")?;
    let arg = p_arg(a, "path")?;
    let mut p = profile(state, &id);
    let done = health::fix(&mut p, kind, arg.as_deref(), &hp_fs::detect_steam_libraries(), &discover::profiles_dir())?;
    if let Some(t) = state.settings.mod_profiles.find_mut(&id) {
        *t = p;
    }
    state.settings_dirty = true;
    reapply_if_active(state, &id);
    Ok(ToolResult::json(json!({ "id": id, "fix": kind.id(), "done": done })))
}

fn find_mods(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    if a.opt_bool("rescan")? == Some(true) {
        discover::find_now(state);
    }
    let copies = a.opt_bool("include_test_copies")? == Some(true);
    let secs = a.opt_u64("wait_secs", 0, 60)?.unwrap_or(0);
    let done = discover::wait(state, std::time::Duration::from_secs(secs));
    let rt = &state.runtime.mod_profiles;
    let hidden = rt.last.as_ref().map(|l| &l.hidden);
    Ok(ToolResult::json(json!({
        "enabled": discover::enabled(state),
        "auto_find_at_startup": state.settings.mods.auto_find_at_startup,
        "scanning": !done,
        "found": rt.last.as_ref().map(|l| serde_json::to_value(&l.found).unwrap_or(Value::Null)),
        "hidden_count": hidden.map_or(0, Vec::len),
        "test_copies": if copies { hidden.map(|h| serde_json::to_value(h).unwrap_or(Value::Null)) } else { None },
        "folders": rt.last.as_ref().map(|l| l.folders),
        "millis": rt.last.as_ref().map(|l| l.millis),
        "offered": serde_json::to_value(&rt.offer).unwrap_or(Value::Null),
        "map_prompt": rt.map_offer.as_ref().map(|f| serde_json::to_value(f).unwrap_or(Value::Null)),
    })))
}

fn new_maps_json(list: &[mp::new_maps::ProfileNew]) -> Vec<Value> {
    list.iter()
        .map(|p| json!({ "id": p.id, "name": p.name, "count": p.maps.len(), "maps": p.maps.iter().map(|m| s(m)).collect::<Vec<_>>() }))
        .collect()
}

fn list_new_maps(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let only = match a.opt_str("id", MAX_ID)?.map(str::trim).filter(|i| !i.is_empty()) {
        Some(_) => Some(profile_id(state, a)?),
        None => None,
    };
    let mut list = mp::new_maps::list_now(state);
    if let Some(id) = &only {
        list.retain(|p| &p.id == id);
    }
    Ok(ToolResult::json(json!({
        "enabled": state.settings.mods.new_maps,
        "toast": state.settings.mods.new_maps_toast,
        "total": list.iter().map(|p| p.maps.len()).sum::<usize>(),
        "profiles": new_maps_json(&list),
    })))
}

fn mark_maps_seen(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = profile_id(state, a)?;
    let paths = paths_arg(a, "paths")?;
    let marked = mp::new_maps::mark_now(state, &id, paths.as_deref())?;
    let left = state.runtime.mod_profiles.new_maps.of(&id).map_or(0, |p| p.maps.len());
    Ok(ToolResult::json(json!({ "id": id, "marked": marked, "remaining": left })))
}

fn answer_mod_prompt(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let answer = a.opt_enum("answer", ANSWERS)?.unwrap_or_default();
    let path = p_arg(a, "path")?;
    match (answer.as_str(), path) {
        ("not_now", p) => {
            let n = discover::not_now(state, p.as_deref());
            Ok(ToolResult::json(json!({ "not_now": n })))
        }
        ("set_up", Some(p)) => {
            discover::set_up(state, &p)?;
            Ok(ToolResult::json(json!({ "confirmation_open": true, "note": "confirm_add_mod adds it." })))
        }
        ("ignore", Some(p)) => {
            discover::ignore(state, &p)?;
            Ok(ToolResult::json(json!({ "ignored": s(&p) })))
        }
        _ => Err("give path (find_mods lists the mods offered)".to_owned()),
    }
}

fn pick_mod_for_map(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let (path, stored) = match p_arg(a, "path")? {
        Some(p) => (p, None),
        None => {
            let p = state.doc.path().map(Path::to_path_buf).ok_or("no map is open: give path")?;
            let m: mp::MapProfile = state.sidecar.get();
            (p, Some(m.id))
        }
    };
    let pick = mp::pick_for_map(&state.settings.mod_profiles, &path, stored.as_deref());
    let (kind, ids) = match pick {
        mp::MapPick::None => ("none", vec![]),
        mp::MapPick::One(i) => ("one", vec![i]),
        mp::MapPick::Ambiguous(v) => ("ambiguous", v),
    };
    Ok(ToolResult::json(json!({
        "map": s(&path),
        "pick": kind,
        "profiles": ids,
        "pending_question": state.runtime.mod_profiles.ask_map.as_ref().map(|(m, v)| json!({ "map": s(m), "profiles": v })),
    })))
}

fn choose_mod_for_map(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = a.str("id", MAX_ID)?.to_owned();
    if a.opt_bool("never_ask")? == Some(true) {
        state.settings.mod_profiles.never_ask = true;
        state.settings_dirty = true;
    }
    let changed = mp::choose_for_map(state, &id)?;
    Ok(ToolResult::json(json!({ "active": state.settings.mod_profiles.active, "changed": changed })))
}

fn export_mod_profile(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = profile_id(state, a)?;
    let path = local_path(a.str("path", MAX_PATH)?)?;
    let p = profile(state, &id);
    let text = portable::export(&p, &portable::Roots::system(None))?;
    portable::write_file(&path, &text, a.opt_bool("overwrite")? == Some(true))?;
    Ok(ToolResult::json(json!({ "id": id, "path": s(&path), "bytes": text.len() })))
}

fn import_mod_profile(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    confirmed(a)?;
    let path = local_path(a.str("path", MAX_PATH)?)?;
    let mod_dir = p_arg(a, "mod_dir")?;
    let text = portable::read_file(&path)?;
    let (p, notes) = portable::import(&text, &portable::Roots::system(None), mod_dir.as_deref())?;
    if let Some(existing) = state.settings.mod_profiles.by_game_dir(&p.game_dir) {
        return Err(format!("{} already has the profile {}", p.game_dir.display(), existing.id));
    }
    let id = mp::add_profile(state, p, a.opt_bool("activate")? == Some(true))?;
    Ok(ToolResult::json(json!({ "id": id, "notes": notes })))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    #[test]
    fn mod_profile_tools() {
        let mut s = hp_app::testing::test_state();
        let dir = std::env::temp_dir().join(format!("hp_mcp_modprof_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let m = dir.join("MyMod");
        std::fs::create_dir_all(m.join("fgd")).unwrap();
        std::fs::write(m.join("gameinfo.txt"), "GameInfo { game \"My Mod\" FileSystem { SteamAppId 243730 SearchPaths { Game \"|gameinfo_path|.\" } } }").unwrap();
        std::fs::write(m.join("fgd").join("a.fgd"), "@PointClass = a_ent : \"A\" []\n").unwrap();
        let path = m.display().to_string();
        let gi = ok(&mut s, "read_gameinfo", json!({ "path": path }));
        assert_eq!(gi["app_id"], 243730);
        let an = ok(&mut s, "analyse_mod", json!({ "path": path }));
        assert_eq!(an["profile"]["name"], "My Mod");
        err(&mut s, "add_mod_profile", json!({ "path": path }));
        let c = ok(&mut s, "add_mod_profile", json!({ "path": path, "show_confirmation": true, "generate_main_fgd": false }));
        assert_eq!(c["confirmation_open"], true);
        ok(&mut s, "confirm_add_mod", json!({}));
        let added = ok(&mut s, "confirm_add_mod", json!({ "add": true, "activate": false }));
        let id = added["id"].as_str().unwrap().to_owned();
        let l = ok(&mut s, "list_mod_profiles", json!({}));
        assert_eq!(l["count"], 1);
        err(&mut s, "add_mod_profile", json!({ "path": path, "confirm": true }));
        ok(&mut s, "switch_mod_profile", json!({ "id": id }));
        assert_eq!(s.settings.mod_profiles.active, id);
        assert!(s.settings.game.extra_fgds.iter().any(|f| f.ends_with("a.fgd")), "the base game FGD comes first when the SDK is installed");
        ok(&mut s, "update_mod_profile", json!({ "launch_args": "-dev", "confirm": true }));
        assert_eq!(s.settings.compile.game_args, "-dev", "the active profile applies live");
        let h = ok(&mut s, "mod_health", json!({}));
        assert!(h["problems"].as_array().unwrap().iter().any(|p| p["id"] == "no_main_fgd"));
        ok(&mut s, "fix_mod_problem", json!({ "fix": "remove_missing_map_dirs", "confirm": true }));
        let b = ok(&mut s, "build_mod_fgds", json!({}));
        assert!(b["set"]["files"].as_array().unwrap().iter().any(|f| f["path"].as_str().unwrap().ends_with("a.fgd")));
        let file = dir.join("p.cseetmod").display().to_string();
        ok(&mut s, "export_mod_profile", json!({ "path": file }));
        err(&mut s, "export_mod_profile", json!({ "path": file }));
        err(&mut s, "import_mod_profile", json!({ "path": file, "confirm": true }));
        let pick = ok(&mut s, "pick_mod_for_map", json!({ "path": m.join("mapsrc").join("x.vmf").display().to_string() }));
        assert_eq!(pick["pick"], "one");
        ok(&mut s, "import_hammer_configs", json!({ "dry_run": true }));
        ok(&mut s, "find_mods", json!({}));
        err(&mut s, "answer_mod_prompt", json!({ "answer": "set_up" }));
        ok(&mut s, "answer_mod_prompt", json!({ "answer": "not_now" }));
        err(&mut s, "remove_mod_profile", json!({ "id": id, "confirm": true }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn user_added_mods_and_new_maps_tools() {
        let mut s = hp_app::testing::test_state();
        let dir = std::env::temp_dir().join(format!("hp_mcp_mods_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // The tests live in the temp folder, which the default patterns ignore.
        s.settings.mods.ignore_paths.clear();
        s.runtime.mod_profiles.new_maps.base = Some(dir.join("appdata"));
        let m = dir.join("MyMod");
        let gi = "GameInfo { game \"My Mod\" FileSystem { SteamAppId 243730 SearchPaths { Game \"|gameinfo_path|.\" } } }";
        std::fs::create_dir_all(m.join("mapsrc")).unwrap();
        std::fs::write(m.join("gameinfo.txt"), gi).unwrap();
        std::fs::write(m.join("mapsrc").join("a.vmf"), "").unwrap();
        let path = m.display().to_string();
        let added = ok(&mut s, "add_mod_profile", json!({ "path": path, "confirm": true, "generate_main_fgd": false, "activate": false }));
        let id = added["id"].as_str().unwrap().to_owned();

        // The settings are plain switches and patterns: MCP reads and sets them.
        assert!(super::super::tools_settings::read_only("mods.auto_find_at_startup").is_none());
        assert!(super::super::tools_settings::read_only("mods.ignore_paths").is_none());
        let all = super::super::tools_settings::settings_json(&s.settings);
        assert_eq!(all["mods"]["auto_find_at_startup"], false);
        assert_eq!(all["mods"]["new_maps_toast"], false);
        assert!(all["mods"]["new_maps_ignore"].as_array().unwrap().iter().any(|p| p == "*_review*"));

        // find_mods: off at start-up, reports the hidden test copies.
        let f = ok(&mut s, "find_mods", json!({}));
        assert_eq!(f["enabled"], false);
        assert_eq!(f["auto_find_at_startup"], false);
        assert_eq!(f["hidden_count"], 0);
        assert!(f["test_copies"].is_null());
        let f = ok(&mut s, "find_mods", json!({ "include_test_copies": true }));
        assert!(f["found"].is_null(), "nothing was scanned: {f}");

        // New maps: the first look seeds, later VMFs are counted, review copies are not.
        let l = ok(&mut s, "list_new_maps", json!({}));
        assert_eq!(l["total"], 0, "{l}");
        std::fs::write(m.join("mapsrc").join("b.vmf"), "").unwrap();
        std::fs::write(m.join("mapsrc").join("c.vmf"), "").unwrap();
        std::fs::write(m.join("mapsrc").join("b_review.vmf"), "").unwrap();
        let l = ok(&mut s, "list_new_maps", json!({ "id": id }));
        assert_eq!(l["total"], 2, "{l}");
        assert_eq!(l["profiles"][0]["count"], 2);
        err(&mut s, "list_new_maps", json!({ "id": "nope" }));
        let b = m.join("mapsrc").join("b.vmf").display().to_string();
        let r = ok(&mut s, "mark_maps_seen", json!({ "id": id, "paths": [b] }));
        assert_eq!((r["marked"].as_u64(), r["remaining"].as_u64()), (Some(1), Some(1)));
        let r = ok(&mut s, "mark_maps_seen", json!({ "id": id }));
        assert_eq!(r["remaining"], 0);
        assert!(dir.join("appdata").join(&id).join("seen_maps.json").is_file());
        assert!(!m.join("seen_maps.json").exists() && !m.join("mapsrc").join("seen_maps.json").exists());

        // A profile's own patterns.
        ok(&mut s, "update_mod_profile", json!({ "id": id, "new_maps_ignore": ["c*"], "confirm": true }));
        let p = ok(&mut s, "get_mod_profile", json!({ "id": id }));
        assert_eq!(p["new_maps_ignore"][0], "c*");
        let l = ok(&mut s, "list_new_maps", json!({}));
        assert_eq!(l["total"], 1, "the review copy is not left out any more: {l}");
        ok(&mut s, "update_mod_profile", json!({ "id": id, "new_maps_ignore_default": true, "confirm": true }));
        assert!(ok(&mut s, "get_mod_profile", json!({ "id": id }))["new_maps_ignore"].is_null());

        // The map prompt is answered through answer_mod_prompt.
        let n = dir.join("NewMod");
        std::fs::create_dir_all(n.join("mapsrc")).unwrap();
        std::fs::write(n.join("gameinfo.txt"), gi.replace("My Mod", "New Mod")).unwrap();
        hp_app::mod_profiles::discover::offer_for_map(&mut s, &n.join("mapsrc").join("x.vmf"));
        let f = ok(&mut s, "find_mods", json!({}));
        assert_eq!(f["map_prompt"]["name"], "New Mod");
        ok(&mut s, "answer_mod_prompt", json!({ "answer": "ignore", "path": n.display().to_string() }));
        assert!(ok(&mut s, "find_mods", json!({}))["map_prompt"].is_null());
        assert_eq!(s.settings.mod_profiles.ignored.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
