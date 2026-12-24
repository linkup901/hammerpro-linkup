//! CSEET: read-only view of Settings > Privacy and network for AI apps. On purpose there is no tool here (or
//! anywhere) that changes Offline only, the AI permission mode, the levels or the allowed folders: an AI must
//! never be able to raise its own permissions. set_setting refuses every privacy.* and mcp.* path.

use hp_app::AppState;
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, R};

domain! { "privacy";
    get_ai_permissions: Read, "AI permissions (read only)",
        "Settings > Privacy and network, read only: Offline only, LAN collaboration, the AI permission mode \
        (ask, levels, auto, and the mode of this session when the user changed it for the session), the choice of \
        each level (read_only, edit_map, compile, write_files, run_programs: allow, ask or deny), the extra folders \
        AI tools may write into, the level each given tool needs, and the newest AI actions (the AI actions log, \
        also written to ai-actions.log), the approval timeout and how paths outside the allowed folders are \
        handled (the user is asked; nothing to do on your side but wait for the answer). \
        changed_outside_settings_ui tells whether these settings were changed outside Settings (in the \
        settings file or by another program) since the user last set or confirmed them there, with the \
        confirmed and the current value of each; only the user can answer that, in the Hammer Pro window. \
        Only the user changes these, in Settings: no MCP tool can.",
        {
            "tools": strings("Tool names whose permission level to answer.", 64),
            "recent": integer("Newest AI actions listed (default 20).", 0, 500),
        }, [];
}

fn get_ai_permissions(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let p = &state.settings.privacy;
    let recent = a.opt_u64("recent", 0, 500)?.unwrap_or(20) as usize;
    let tools: Vec<Value> = a
        .strings("tools", 64)?
        .iter()
        .map(|t| {
            let known = super::tools::all_specs().any(|s| s.name == t.as_str());
            json!({ "tool": t, "known": known, "level": super::netsec::level_name(super::netsec::level_of(t)),
                "network": super::netsec::NETWORK_TOOLS.contains(&t.as_str()) })
        })
        .collect();
    let rt = &state.runtime.mcp;
    let actions: Vec<Value> = rt
        .recent
        .iter()
        .rev()
        .take(recent)
        .map(|e| json!({ "time": e.time, "tool": e.tool, "level": super::netsec::level_name(e.level),
            "outcome": e.outcome, "detail": e.detail }))
        .collect();
    Ok(ToolResult::json(json!({
        "offline_only": p.offline_only,
        "allow_lan_collab": p.allow_lan_collab,
        "ai_mode": serde_json::to_value(p.ai_mode).unwrap_or(Value::Null),
        "session_mode": rt.session_mode.and_then(|m| serde_json::to_value(m).ok()),
        "effective_mode": serde_json::to_value(rt.mode(p)).unwrap_or(Value::Null),
        "levels": serde_json::to_value(&p.ai_levels).unwrap_or(Value::Null),
        "extra_write_folders": p.ai_extra_roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>(),
        "auto_may_open_outside_read_only": p.ai_auto_read_outside,
        "network_paths_prompt": p.ai_allow_unc,
        "approval_timeout_seconds": p.prompt_timeout().as_secs(),
        "outside_folders": "A path outside these folders is not refused: Hammer Pro asks the user (Allow once / Always allow this folder / Deny) and the call waits up to approval_timeout_seconds. Never refused hard: none of these. Always refused: \"..\", device paths, drive-relative paths, network paths unless network_paths_prompt, Windows and Program Files (writes), credential, browser profile and AI app configuration folders, Hammer Pro's settings file and the AI actions log, and everything while offline_only.",
        "tools": tools,
        "recent_actions": actions,
        "actions_log": rt.actions_log.as_ref().map(|p| p.display().to_string()),
        "changed_outside_settings_ui": state.runtime.settings_sync.seen.report(),
        "note": "Read only: the user changes these in Settings > Privacy and network.",
    })))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    fn call(state: &mut hp_app::AppState, name: &str, v: serde_json::Value) -> serde_json::Value {
        match super::super::tools::run(state, name, &v) {
            super::super::tools::Outcome::Done(r) => {
                assert!(!r.is_error, "{name}: {}", r.first_text());
                r.structured.clone().unwrap_or_else(|| serde_json::from_str(r.first_text()).unwrap())
            }
            _ => panic!("{name}: not answered at once"),
        }
    }

    fn refused(state: &mut hp_app::AppState, name: &str, v: serde_json::Value) -> String {
        match super::super::tools::run(state, name, &v) {
            super::super::tools::Outcome::Done(r) => {
                assert!(r.is_error, "{name} {v} must be refused");
                r.first_text().to_owned()
            }
            _ => panic!("{name}: not answered at once"),
        }
    }

    #[test]
    fn permissions_are_readable_but_never_writable() {
        let mut s = hp_app::testing::test_state();
        let r = call(&mut s, "get_ai_permissions", json!({ "tools": ["set_setting", "get_map_info", "dispatch_batch"] }));
        assert_eq!(r["ai_mode"], "levels");
        assert_eq!(r["tools"][0]["level"], "write files");
        assert_eq!(r["tools"][1]["level"], "read-only");
        assert_eq!(r["tools"][2]["level"], "compile");
        let before = s.settings.privacy.clone();
        for (path, value) in [
            ("privacy.ai_mode", json!("auto")),
            ("privacy.offline_only", json!(true)),
            ("privacy.allow_lan_collab", json!(true)),
            ("privacy.ai_levels.run_programs", json!("allow")),
            ("privacy.ai_levels.write_files", json!("allow")),
            ("privacy.ai_extra_roots", json!(["C:/"])),
        ] {
            let e = refused(&mut s, "set_setting", json!({ "path": path, "value": value }));
            assert!(e.contains("read only"), "{path}: {e}");
        }
        assert_eq!(s.settings.privacy, before);
        // No tool besides get_ai_permissions mentions the privacy settings as something it changes.
        for spec in super::super::tools::all_specs() {
            let n = spec.name;
            assert!(
                !(n.contains("privacy") || n.contains("permission") || n.contains("offline") || n.contains("ai_mode"))
                    || n == "get_ai_permissions",
                "{n}: AI apps must not get a tool that touches their own permissions"
            );
        }
    }
}