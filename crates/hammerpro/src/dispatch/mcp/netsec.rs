//! CSEET: AI (MCP) permission levels, allowed write folders and the AI
//! actions log. Every tool call from an AI app goes through [`gate`] before
//! it runs, whatever the permission mode.

use std::io::Write;
use std::path::{Component, Path, PathBuf};

use hp_app::AppState;
use hp_app::runtime::AiActionEntry;
use hp_app::settings::{AiChoice, AiLevel, Settings};
use hp_mcp::tools::ToolKind;
use serde_json::Value;

/// Tools that run the map compilers.
const COMPILE: &[&str] = &[
    "compile_map",
    "compile_with_options",
    "cancel_compile",
    "bake_lighting",
    "check_leaks",
    "nav_mesh",
    "set_compile_options",
    // CSEET: batch compiles on this PC and the LAN workers.
    "dispatch_batch",
    "cancel_batch",
];

/// Tools that write files other than the open map, or change settings files.
const WRITE_FILES: &[&str] = &[
    "add_fgd",
    "add_worker",
    "remove_fgd",
    "remove_worker",
    "set_workers",
    "bake_shader_graph",
    "collect_map_assets",
    "color_correction_generate",
    "combine_props",
    "create_compiler",
    "create_prefab",
    "decompile_bsp",
    "delete_compiler",
    "delete_storage",
    "displacement_to_mesh",
    "edit_material",
    "edit_prop_collision",
    "edit_rad_file",
    "edit_soundscape",
    "edit_vtf",
    "export_blend_masks",
    "export_heightmap",
    "export_obj",
    "export_objects",
    "export_vtf",
    "map_order",
    "reset_compilers",
    "select_compiler",
    "set_app_mounts",
    "set_compiler",
    "set_game",
    "set_keybinding",
    "set_lighting_auto",
    "set_lighting_options",
    "set_model_compiler",
    "set_protect_options",
    "set_setting",
    "sniffer_set_settings",
    "sound_edit",
    "team_mapping_save_recovery",
    "transition_copy_from_other",
    // CSEET Prep for Workshop: writes the staging copy and the checklist (never the mod folder, never uploads).
    "workshop_apply_fixes",
    "workshop_checklist",
];

/// Tools that start programs, drive the editor UI (which can reach any
/// button) or use the network.
const RUN_PROGRAMS: &[&str] = &[
    "apply_update",
    "blender_pull",
    "blender_setup",
    "cancel_release",
    "check_for_updates",
    "discover_workers",
    "get_worker_status",
    "launch_game",
    "live_link_fire",
    "live_link_push",
    "live_link_start",
    "live_link_stop",
    "live_link_teleport",
    "moderate_team_session",
    "open_release_window",
    "publish_workshop",
    "run_action",
    "run_benchmark",
    "send_to_blender",
    "set_team_access",
    "simulate_gpu_device_loss",
    "sniffer_cancel",
    "sniffer_start",
    "start_release",
    "team_mapping_camera",
    "team_mapping_chat",
    "team_mapping_host",
    "team_mapping_join",
    "team_mapping_leave",
    "team_mapping_ping",
    "team_mapping_reconnect",
    "ui_click",
    "ui_double_click",
    "ui_drag",
    "ui_key",
    "ui_move",
    "ui_scroll",
    "ui_type",
];

/// Tools that use the network and stay refused in Offline only mode.
pub(crate) const NETWORK_TOOLS: &[&str] = &[
    "apply_update",
    "check_for_updates",
    "moderate_team_session",
    "publish_workshop",
    "set_team_access",
    "start_release",
    "team_mapping_camera",
    "team_mapping_chat",
    "team_mapping_host",
    "team_mapping_join",
    "team_mapping_leave",
    "team_mapping_ping",
    "team_mapping_reconnect",
];
pub(crate) fn level_of(tool: &str) -> AiLevel {
    let tool = super::aliases::canonical(tool); // CSEET: a retired name has the level of the tool it runs
    if COMPILE.contains(&tool) {
        return AiLevel::Compile;
    }
    if WRITE_FILES.contains(&tool) {
        return AiLevel::WriteFiles;
    }
    if RUN_PROGRAMS.contains(&tool) {
        return AiLevel::RunPrograms;
    }
    match super::tools::all_specs().find(|s| s.name == tool).map(|s| s.kind) {
        Some(ToolKind::Read) => AiLevel::ReadOnly,
        Some(_) => AiLevel::EditMap,
        // Unknown tools are refused by the dispatcher; never allow them silently.
        None => AiLevel::RunPrograms,
    }
}

pub(crate) fn level_name(level: AiLevel) -> &'static str {
    match level {
        AiLevel::ReadOnly => "read-only",
        AiLevel::EditMap => "edit map",
        AiLevel::Compile => "compile",
        AiLevel::WriteFiles => "write files",
        AiLevel::RunPrograms => "run programs",
    }
}

/// Folders AI tools may write into.
pub(crate) fn allowed_roots(state: &AppState) -> Vec<PathBuf> {
    let s = &state.settings;
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(dir) = state.doc.path().and_then(Path::parent) {
        roots.push(dir.to_path_buf());
    }
    roots.extend(s.game.game_dirs.values().cloned());
    roots.extend(s.game.gmod_root.iter().cloned());
    roots.extend(s.game.extra_game_dirs.iter().cloned());
    roots.extend(s.game.map_dir.iter().cloned());
    roots.push(Settings::config_dir());
    roots.push(Settings::cache_dir());
    roots.push(Settings::autosave_dir());
    roots.extend(s.privacy.ai_extra_roots.iter().cloned());
    roots.retain(|r| !r.as_os_str().is_empty() && r.is_absolute());
    roots
}

/// The map and game folders (not the user's extra folders): writes there
/// stay allowed even under Program Files (Steam libraries).
fn game_roots(state: &AppState) -> Vec<PathBuf> {
    let s = &state.settings;
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(dir) = state.doc.path().and_then(Path::parent) {
        roots.push(dir.to_path_buf());
    }
    roots.extend(s.game.game_dirs.values().cloned());
    roots.extend(s.game.gmod_root.iter().cloned());
    roots.extend(s.game.extra_game_dirs.iter().cloned());
    roots.extend(s.game.map_dir.iter().cloned());
    roots.retain(|r| r.is_absolute());
    roots
}

/// Removes `.` and resolves `..` without touching the disk. None when `..`
/// would climb above the start of the path.
pub(crate) fn normalize(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    let mut depth = 0usize;
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if depth == 0 {
                    return None;
                }
                out.pop();
                depth -= 1;
            }
            Component::Normal(p) => {
                out.push(p);
                depth += 1;
            }
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}

fn key_text(path: &Path) -> String {
    let t = path.to_string_lossy().replace('\\', "/");
    let t = t.trim_end_matches('/').to_owned();
    if cfg!(windows) { t.to_lowercase() } else { t }
}

pub(crate) fn inside(path: &Path, roots: &[PathBuf]) -> bool {
    let Some(p) = normalize(path) else { return false };
    let p = key_text(&p);
    roots.iter().filter_map(|r| normalize(r)).any(|r| {
        let r = key_text(&r);
        !r.is_empty() && (p == r || p.starts_with(&format!("{r}/")))
    })
}

fn is_path_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(
        k.as_str(),
        "path"
            | "paths"
            | "file"
            | "files"
            | "filename"
            | "folder"
            | "dir"
            | "directory"
            | "output"
            | "out"
            | "destination"
            | "dest"
            | "save_as"
    ) || ["_path", "_file", "_folder", "_dir", "_paths", "_files"].iter().any(|s| k.ends_with(s))
}

fn collect_paths<'a>(v: &'a Value, key: Option<&str>, out: &mut Vec<&'a str>) {
    match v {
        Value::Object(map) => {
            for (k, v) in map {
                collect_paths(v, Some(k), out);
            }
        }
        Value::Array(items) => {
            for v in items {
                collect_paths(v, key, out);
            }
        }
        Value::String(s) if key.is_some_and(is_path_key) => out.push(s),
        _ => {}
    }
}

/// Tools whose path arguments are only read (opened), never written.
pub(crate) const READ_PATH_TOOLS: &[&str] = &["open_map", "scene_timeline"];

/// What a tool does with a path, for the folder prompt.
pub(crate) fn verb_for(tool: &str, path: &Path) -> &'static str {
    if tool == "open_map" {
        "open"
    } else if READ_PATH_TOOLS.contains(&tool) {
        "read"
    } else if path.exists() {
        "write"
    } else {
        "create"
    }
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// CSEET: system and credential places an AI tool may never touch, inside
/// the allowed folders or not, prompted or not. `(place, reason, writes only)`.
pub(crate) fn protected_places() -> Vec<(PathBuf, &'static str, bool)> {
    const SYSTEM: &str = "a Windows system folder";
    const PROGRAMS: &str = "the installed programs folder";
    const CREDENTIALS: &str = "a credentials folder";
    const BROWSER: &str = "a web browser profile";
    const AI_CONFIG: &str = "the configuration of an AI app";
    const HP: &str = "Hammer Pro's own settings (privacy settings are changed only in Settings)";
    let mut out: Vec<(PathBuf, &'static str, bool)> = Vec::new();
    for v in ["SystemRoot", "windir"] {
        if let Some(d) = env_dir(v) {
            out.push((d, SYSTEM, false));
        }
    }
    for v in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData"] {
        if let Some(d) = env_dir(v) {
            out.push((d, PROGRAMS, true));
        }
    }
    if let Some(home) = env_dir("USERPROFILE").or_else(|| env_dir("HOME")) {
        for (sub, why) in [
            (".ssh", CREDENTIALS),
            (".gnupg", CREDENTIALS),
            (".aws", CREDENTIALS),
            (".azure", CREDENTIALS),
            (".kube", CREDENTIALS),
            (".docker", CREDENTIALS),
            (".git-credentials", CREDENTIALS),
            (".netrc", CREDENTIALS),
            (".config/gh", CREDENTIALS),
            (".claude", AI_CONFIG),
            (".claude.json", AI_CONFIG),
            (".codex", AI_CONFIG),
            (".cursor", AI_CONFIG),
            (".gemini", AI_CONFIG),
            (".continue", AI_CONFIG),
            (".mozilla", BROWSER),
        ] {
            out.push((home.join(sub), why, false));
        }
    }
    if let Some(roaming) = env_dir("APPDATA") {
        for (sub, why) in [
            ("Claude", AI_CONFIG),
            ("Code/User", AI_CONFIG),
            ("Cursor/User", AI_CONFIG),
            ("Mozilla/Firefox", BROWSER),
            ("Opera Software", BROWSER),
            ("Microsoft/Credentials", CREDENTIALS),
            ("Microsoft/Protect", CREDENTIALS),
        ] {
            out.push((roaming.join(sub), why, false));
        }
    }
    if let Some(local) = env_dir("LOCALAPPDATA") {
        for (sub, why) in [
            ("Google/Chrome/User Data", BROWSER),
            ("Microsoft/Edge/User Data", BROWSER),
            ("BraveSoftware", BROWSER),
            ("Vivaldi/User Data", BROWSER),
            ("Chromium/User Data", BROWSER),
            ("AnthropicClaude", AI_CONFIG),
            ("Microsoft/Credentials", CREDENTIALS),
        ] {
            out.push((local.join(sub), why, false));
        }
    }
    out.push((Settings::default_path(), HP, false));
    out.push((Settings::config_dir().join("logs"), "the AI actions log", false));
    out.push((hp_mcp::registry::instances_dir(), HP, false));
    out
}

/// Why `path` is a protected place, if it is one. `write` is false for tools
/// that only read the path.
/// Game folders in `exempt` lift the "writes only" places (a Steam library in
/// Program Files).
pub(crate) fn protected(path: &Path, write: bool, exempt: &[PathBuf]) -> Option<&'static str> {
    if let (Some(dir), Some(name)) = (path.parent(), path.file_name())
        && inside(dir, &[Settings::config_dir()])
        && key_text(dir) == key_text(&Settings::config_dir())
    {
        let n = name.to_string_lossy().to_lowercase();
        if n.starts_with("settings") && n.contains(".toml") {
            return Some("Hammer Pro's own settings (privacy settings are changed only in Settings)");
        }
    }
    protected_places()
        .into_iter()
        .find(|(place, _, writes_only)| {
            (write || !writes_only)
                && inside(path, std::slice::from_ref(place))
                && !(*writes_only && inside(path, exempt))
        })
        .map(|(_, why, _)| why)
}

/// Checks the path arguments of a non-read tool. Hard refusals (`Err`):
/// `..`, network paths (unless the user allows them), drive-relative paths
/// and protected places. Paths that are only outside the allowed folders
/// come back in `Ok` so the user can be asked.
pub(crate) fn check_paths_for(
    roots: &[PathBuf],
    level: AiLevel,
    args: &Value,
    tool: &str,
    allow_unc: bool,
    exempt: &[PathBuf],
) -> Result<Vec<PathBuf>, String> {
    if level == AiLevel::ReadOnly {
        return Ok(Vec::new());
    }
    let write = !READ_PATH_TOOLS.contains(&tool);
    let mut paths = Vec::new();
    collect_paths(args, None, &mut paths);
    let mut outside = Vec::new();
    for raw in paths {
        let text = raw.trim();
        if text.is_empty() {
            continue;
        }
        let p = Path::new(text);
        if p.components().any(|c| c == Component::ParentDir) {
            return Err(format!(
                "the path \"{text}\" uses \"..\"; give the full path instead (Hammer Pro asks the user about folders outside the allowed ones)"
            ));
        }
        let slashed = text.replace('\\', "/");
        if slashed.starts_with("//?/") || slashed.starts_with("//./") {
            return Err(format!("the path \"{text}\" is a device path; AI tools may not use these"));
        }
        if slashed.starts_with("//") && !allow_unc {
            return Err(format!(
                "the path \"{text}\" is a network path; AI tools may only use this computer's drives (the user can allow network paths in Settings > Privacy and network)"
            ));
        }
        if matches!(p.components().next(), Some(Component::Prefix(_))) && !p.has_root() {
            return Err(format!("the path \"{text}\" is relative to a drive's current folder; give the full path"));
        }
        if (p.is_absolute() || p.has_root() || slashed.starts_with("//"))
            && let Some(why) = protected(p, write, exempt)
        {
            return Err(format!("the path \"{text}\" is in {why}; AI tools may never use it"));
        }
        if (p.is_absolute() || p.has_root() || slashed.starts_with("//")) && !inside(p, roots) {
            outside.push(p.to_path_buf());
        }
    }
    Ok(outside)
}

/// The older all-or-nothing check (tests): a path outside the roots is an error.
#[cfg(test)]
pub(crate) fn check_paths(roots: &[PathBuf], level: AiLevel, args: &Value) -> Result<(), String> {
    match check_paths_for(roots, level, args, "", false, roots)? {
        v if v.is_empty() => Ok(()),
        v => Err(format!("the path \"{}\" is outside the folders AI tools may write to", v[0].display())),
    }
}

/// The folder prompt for paths outside the allowed folders.
pub(crate) fn folder_ask(tool: &str, outside: &[PathBuf]) -> hp_app::runtime::FolderAsk {
    let verb = outside.first().map_or("write", |p| verb_for(tool, p)).to_owned();
    let mut folders: Vec<PathBuf> = Vec::new();
    for p in outside {
        let dir = if p.is_dir() { p.clone() } else { p.parent().map_or_else(|| p.clone(), Path::to_path_buf) };
        if !folders.iter().any(|f| key_text(f) == key_text(&dir)) {
            folders.push(dir);
        }
    }
    hp_app::runtime::FolderAsk { verb, paths: outside.to_vec(), folders }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Gate {
    Run,
    Ask,
    /// CSEET Review and approvals: Ask mode with "Stage automatic fixes for review" on: a map edit runs
    /// staged and waits in the Review panel instead of asking before it runs.
    Stage,
    /// CSEET: the call waits only because a path is outside the allowed
    /// folders: the user is asked (Allow once / Always allow this folder / Deny).
    AskFolder(hp_app::runtime::FolderAsk),
    Refuse(String),
}

/// Map-edit tools that are never staged (they save, open, undo or decide on proposals).
pub(crate) const NEVER_STAGED: &[&str] = &[
    "save_map",
    "open_map",
    "undo",
    "redo",
    "approve_proposal",
    "reject_proposal",
    "set_proposal_items",
    "preview_proposal",
    "stage_tool_call",
    "set_review_settings",
];

/// Decides what happens with a tool call. Offline only overrides everything;
/// path confinement applies in every mode, Auto included.
#[cfg(test)]
pub(crate) fn gate(state: &AppState, tool: &str, args: &Value) -> (AiLevel, Gate) {
    gate_with(state, tool, args, &[])
}

/// The gate, with folders the user allowed once for this call (`granted`).
/// Only the dialog's answer fills `granted`, never the AI.
pub(crate) fn gate_with(state: &AppState, tool: &str, args: &Value, granted: &[PathBuf]) -> (AiLevel, Gate) {
    let tool = super::aliases::canonical(tool); // CSEET: a retired name is gated as the tool it runs
    let level = level_of(tool);
    if hp_net::is_offline() {
        let what = if NETWORK_TOOLS.contains(&tool) { "this tool uses the network and " } else { "AI tools are off: " };
        return (
            level,
            Gate::Refuse(format!(
                "{what}Offline only mode is on (only the user can turn it off, in Settings > Privacy and network)"
            )),
        );
    }
    let rt = &state.runtime.mcp;
    let privacy = &state.settings.privacy;
    let mut roots = allowed_roots(state);
    roots.extend(granted.iter().cloned());
    let outside = match check_paths_for(&roots, level, args, tool, privacy.ai_allow_unc, &game_roots(state)) {
        Ok(v) => v,
        Err(e) => return (level, Gate::Refuse(e)),
    };
    let mode = rt.mode(privacy);
    let choice = privacy.decide(mode, level);
    if choice == AiChoice::Deny {
        return (
            level,
            Gate::Refuse(format!(
                "the {} permission level is set to Deny in Settings > Privacy and network (the user can set it to Ask there)",
                level_name(level)
            )),
        );
    }
    if !outside.is_empty() {
        let auto_read = mode == hp_app::settings::AiMode::Auto
            && privacy.ai_auto_read_outside
            && READ_PATH_TOOLS.contains(&tool);
        if !auto_read {
            return (level, Gate::AskFolder(folder_ask(tool, &outside)));
        }
    }
    let gate = match choice {
        AiChoice::Allow => Gate::Run,
        AiChoice::Ask if rt.session_allowed.contains(&level) => Gate::Run,
        AiChoice::Ask
            if level == AiLevel::EditMap
                && !NEVER_STAGED.contains(&tool)
                && hp_app::review::staging_on(state) =>
        {
            Gate::Stage
        }
        AiChoice::Ask => Gate::Ask,
        AiChoice::Deny => unreachable!("handled above"),
    };
    (level, gate)
}

/// CSEET: a friendly name for the AI app from its clientInfo name.
pub(crate) fn client_label(raw: Option<&str>) -> String {
    let Some(raw) = raw else { return "An AI app".to_owned() };
    let l = raw.to_ascii_lowercase();
    let known = if l.contains("codex") {
        Some("Codex")
    } else if l.contains("claude-code") || l.contains("claude code") {
        Some("Claude Code")
    } else if l.contains("claude") {
        Some("Claude")
    } else if l.contains("cursor") {
        Some("Cursor")
    } else if l.contains("gemini") {
        Some("Gemini")
    } else if l == "hammer-pro-bridge" {
        None
    } else {
        return raw.to_owned();
    };
    known.map_or_else(|| "An AI app".to_owned(), str::to_owned)
}
pub(crate) fn actions_log_path() -> PathBuf {
    Settings::config_dir().join("logs").join("ai-actions.log")
}

const RECENT: usize = 200;
const DETAIL: usize = 300;

fn short(text: &str) -> String {
    let mut s: String = text.chars().filter(|c| !c.is_control()).take(DETAIL).collect();
    if text.chars().count() > DETAIL {
        s.push_str("...");
    }
    s
}

fn secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    ["password", "token", "secret", "invitation", "identity", "api_key", "apikey"].iter().any(|w| k.contains(w))
}

/// Hides values of keys that look like secrets before they reach the log.
pub(crate) fn redact(args: &Value) -> Value {
    match args {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), if secret_key(k) { Value::String("<hidden>".into()) } else { redact(v) }))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(redact).collect()),
        other => other.clone(),
    }
}

pub(crate) fn args_text(args: &Value) -> String {
    short(&redact(args).to_string())
}

/// Records one AI action in the session list and appends it to the log file
/// (one JSON object per line).
pub(crate) fn record(state: &mut AppState, tool: &str, level: AiLevel, outcome: &str, detail: &str) {
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let entry =
        AiActionEntry { time, tool: tool.to_owned(), level, outcome: outcome.to_owned(), detail: short(detail) };
    let path = actions_log_path();
    let line = serde_json::json!({
        "time": entry.time,
        "tool": entry.tool,
        "level": level_name(level),
        "outcome": entry.outcome,
        "detail": entry.detail,
    });
    if !cfg!(test) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{line}");
        }
    }
    let rt = &mut state.runtime.mcp;
    rt.actions_log = Some(path);
    rt.recent.push_back(entry);
    while rt.recent.len() > RECENT {
        rt.recent.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn levels_match_the_plan() {
        assert_eq!(level_of("get_map_info"), AiLevel::ReadOnly);
        assert_eq!(level_of("create_brush"), AiLevel::EditMap);
        assert_eq!(level_of("save_map"), AiLevel::EditMap);
        assert_eq!(level_of("compile_map"), AiLevel::Compile);
        assert_eq!(level_of("export_obj"), AiLevel::WriteFiles);
        assert_eq!(level_of("set_setting"), AiLevel::WriteFiles);
        assert_eq!(level_of("launch_game"), AiLevel::RunPrograms);
        assert_eq!(level_of("ui_click"), AiLevel::RunPrograms);
        assert_eq!(level_of("team_mapping_host"), AiLevel::RunPrograms);
        assert_eq!(level_of("no_such_tool"), AiLevel::RunPrograms);
        assert_eq!(level_of("dispatch_batch"), AiLevel::Compile);
        assert_eq!(level_of("set_workers"), AiLevel::WriteFiles);
        assert_eq!(level_of("discover_workers"), AiLevel::RunPrograms);
        assert_eq!(level_of("get_ai_permissions"), AiLevel::ReadOnly);
    }

    #[test]
    fn every_listed_tool_exists() {
        let names: Vec<&str> = super::super::tools::all_specs().map(|s| s.name).collect();
        for t in COMPILE.iter().chain(WRITE_FILES).chain(RUN_PROGRAMS).chain(NETWORK_TOOLS) {
            assert!(names.contains(t), "{t} is not an MCP tool any more");
        }
        for t in NETWORK_TOOLS {
            assert_eq!(level_of(t), AiLevel::RunPrograms, "{t}");
        }
    }

    #[test]
    fn paths_are_confined() {
        let win = cfg!(windows);
        let roots = vec![PathBuf::from(if win { r"C:\maps\proj" } else { "/maps/proj" })];
        let inside_p = if win { r"C:\Maps\proj\sub\a.vmf" } else { "/maps/proj/sub/a.vmf" };
        let outside = if win { r"C:\Windows\system32\x.dll" } else { "/etc/passwd" };
        let edit = AiLevel::EditMap;
        assert!(check_paths(&roots, edit, &json!({ "path": inside_p })).is_ok());
        assert!(check_paths(&roots, edit, &json!({ "path": outside })).is_err());
        assert!(check_paths(&roots, edit, &json!({ "output_file": outside })).is_err());
        assert!(check_paths(&roots, edit, &json!({ "files": [inside_p, outside] })).is_err());
        assert!(check_paths(&roots, edit, &json!({ "path": "../../x.vmf" })).is_err());
        assert!(check_paths(&roots, edit, &json!({ "path": format!("{inside_p}/../../../../x") })).is_err());
        assert!(check_paths(&roots, edit, &json!({ "path": "//server/share/x" })).is_err());
        assert!(check_paths(&roots, edit, &json!({ "path": "a.vmf" })).is_ok());
        assert!(check_paths(&roots, edit, &json!({ "name": outside })).is_ok(), "not a path key");
        assert!(check_paths(&roots, AiLevel::ReadOnly, &json!({ "path": outside })).is_ok());
        let sibling = if win { r"C:\maps\proj2\a" } else { "/maps/proj2/a" };
        assert!(!inside(Path::new(sibling), &roots));
    }

    #[test]
    fn secrets_never_reach_the_log() {
        let v = json!({ "password": "hunter22", "name": "a", "nested": { "invitation": "abc", "token": "tok" }, "keyvalues": {"k": "v"} });
        let text = args_text(&v);
        assert!(!text.contains("hunter22") && !text.contains("abc") && !text.contains("tok\""), "{text}");
        assert!(text.contains("keyvalues"));
    }

    #[test]
    fn modes_gate_calls_and_auto_keeps_confinement() {
        let _l = hp_net::test_lock();
        hp_net::set_offline(false);
        let mut state = hp_app::testing::test_state();
        let run = |s: &AppState, t: &str| gate(s, t, &json!({})).1;
        assert_eq!(run(&state, "get_map_info"), Gate::Run);
        assert_eq!(run(&state, "create_brush"), Gate::Run);
        assert_eq!(run(&state, "compile_map"), Gate::Run);
        assert_eq!(run(&state, "export_obj"), Gate::Ask);
        assert_eq!(run(&state, "launch_game"), Gate::Ask);
        state.runtime.mcp.session_mode = Some(hp_app::settings::AiMode::Ask);
        assert_eq!(run(&state, "create_brush"), Gate::Ask);
        assert_eq!(run(&state, "get_map_info"), Gate::Run);
        state.settings.automation.toggles.insert(hp_app::automation::STAGE_FOR_REVIEW.to_owned(), true);
        assert_eq!(run(&state, "create_brush"), Gate::Stage, "Ask mode stages map edits for review");
        assert_eq!(run(&state, "save_map"), Gate::Ask);
        assert_eq!(run(&state, "export_obj"), Gate::Ask);
        state.settings.automation.toggles.clear();
        state.runtime.mcp.session_mode = Some(hp_app::settings::AiMode::Auto);
        assert_eq!(run(&state, "launch_game"), Gate::Run);
        let outside = if cfg!(windows) { r"C:\Windows\evil.vmf" } else { "/etc/evil.vmf" };
        assert!(matches!(gate(&state, "save_map", &json!({ "path": outside })).1, Gate::Refuse(_)));
        state.runtime.mcp.session_mode = None;
        state.runtime.mcp.session_allowed.push(AiLevel::WriteFiles);
        assert_eq!(run(&state, "export_obj"), Gate::Run);
        state.settings.privacy.ai_levels.compile = AiChoice::Deny;
        assert!(matches!(run(&state, "compile_map"), Gate::Refuse(_)));
        hp_net::set_offline(true);
        assert!(matches!(run(&state, "get_map_info"), Gate::Refuse(_)), "offline overrides Auto and Allow");
        hp_net::set_offline(false);
    }

    #[test]
    fn actions_are_recorded_newest_last() {
        let mut state = hp_app::testing::test_state();
        record(&mut state, "a", AiLevel::ReadOnly, "ok", "");
        record(&mut state, "b", AiLevel::EditMap, "denied", "x");
        let r: Vec<_> = state.runtime.mcp.recent.iter().map(|e| e.tool.as_str()).collect();
        assert_eq!(r, ["a", "b"]);
        assert!(state.runtime.mcp.actions_log.as_ref().unwrap().ends_with("ai-actions.log"));
    }
}
