//! CSEET: tests of the AI approval prompts (folder prompt, timeout, hard blocks).
#![cfg(test)]

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use hp_app::AppState;
use hp_app::runtime::AiAnswer;
use hp_app::settings::{AiChoice, AiMode};
use hp_mcp::protocol::ToolResult;
use hp_mcp::server::{McpServer, ServerConfig, ToolRequest};
use serde_json::{Value, json};

use super::approvals::{Approvals, Go};
use super::netsec::{self, Gate};
use super::tools::{self, AppOp, Outcome};

fn temp_folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hp_aiprompt_{tag}_{}", std::process::id())).join("new folder");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn vmf_in(dir: &Path) -> PathBuf {
    let p = dir.join("outside.vmf");
    std::fs::write(&p, "versioninfo\n{\n}\n").unwrap();
    p
}

fn request(tool: &str, args: Value) -> (ToolRequest, Receiver<ToolResult>) {
    let (mut r, rx) = ToolRequest::new(tool, args);
    r.client = Some("codex-mcp-client".into());
    (r, rx)
}

fn setup() -> (std::sync::MutexGuard<'static, ()>, AppState) {
    let lock = hp_net::test_lock();
    hp_net::set_offline(false);
    (lock, hp_app::testing::test_state())
}

fn answer(state: &mut AppState, a: AiAnswer) {
    let id = state.runtime.mcp.pending.first().expect("a prompt").id;
    state.runtime.mcp.answers.push((id, a));
}

fn logged(state: &AppState, outcome: &str) -> bool {
    state.runtime.mcp.recent.iter().any(|e| e.outcome == outcome)
}

#[test]
fn outside_folder_prompts_and_allow_once_runs_without_adding_the_folder() {
    let (_l, mut state) = setup();
    let vmf = vmf_in(&temp_folder("once"));
    let mut ap = Approvals::default();
    let (r, _rx) = request("open_map", json!({ "path": vmf.display().to_string() }));
    assert!(ap.admit(&mut state, r).is_none(), "waits for the user");
    let p = state.runtime.mcp.pending.first().expect("folder prompt");
    let ask = p.folder.as_ref().expect("a folder prompt, not a level prompt");
    assert_eq!(p.client, "Codex");
    assert_eq!(ask.verb, "open");
    assert_eq!(ask.paths, vec![vmf.clone()]);
    assert_eq!(ask.folders, vec![vmf.parent().unwrap().to_path_buf()]);
    assert!(logged(&state, "folder prompt"));
    answer(&mut state, AiAnswer::Allow);
    let run = ap.answers(&mut state);
    assert_eq!(run.len(), 1);
    assert_eq!(run[0].2, Go::Run("allowed by user"));
    assert!(state.runtime.mcp.pending.is_empty());
    assert!(state.settings.privacy.ai_extra_roots.is_empty(), "allow once adds nothing");
    assert!(logged(&state, "folder allowed once by user"));
    let (r, _rx) = request("open_map", json!({ "path": vmf.display().to_string() }));
    assert!(ap.admit(&mut state, r).is_none(), "the next call asks again");
}

#[test]
fn always_allow_adds_the_folder_and_later_calls_run() {
    let (_l, mut state) = setup();
    let dir = temp_folder("always");
    let vmf = vmf_in(&dir);
    let mut ap = Approvals::default();
    let (r, _rx) = request("open_map", json!({ "path": vmf.display().to_string() }));
    assert!(ap.admit(&mut state, r).is_none());
    answer(&mut state, AiAnswer::AllowFolderAlways);
    assert_eq!(ap.answers(&mut state).len(), 1);
    assert_eq!(state.settings.privacy.ai_extra_roots, vec![dir.clone()]);
    assert!(state.settings_dirty);
    assert!(logged(&state, "folder always allowed by user"));
    let (r, _rx) = request("open_map", json!({ "path": vmf.display().to_string() }));
    assert!(ap.admit(&mut state, r).is_some(), "the folder is allowed now");
}

#[test]
fn deny_answers_denied_by_the_user() {
    let (_l, mut state) = setup();
    let vmf = vmf_in(&temp_folder("deny"));
    let mut ap = Approvals::default();
    let (r, rx) = request("open_map", json!({ "path": vmf.display().to_string() }));
    assert!(ap.admit(&mut state, r).is_none());
    answer(&mut state, AiAnswer::Deny);
    assert!(ap.answers(&mut state).is_empty());
    let res = rx.try_recv().expect("answered");
    assert!(res.is_error && res.first_text().contains("denied by the user"), "{}", res.first_text());
    assert!(state.settings.privacy.ai_extra_roots.is_empty());
    assert!(logged(&state, "denied by user"));
}
#[test]
fn no_answer_times_out_with_a_clear_message() {
    let (_l, mut state) = setup();
    state.settings.privacy.ai_prompt_timeout_secs = 10;
    let vmf = vmf_in(&temp_folder("timeout"));
    let mut ap = Approvals::default();
    let (r, rx) = request("open_map", json!({ "path": vmf.display().to_string() }));
    assert!(ap.admit(&mut state, r).is_none());
    ap.expire(&mut state, Instant::now() + Duration::from_secs(5));
    assert!(rx.try_recv().is_err(), "still waiting before the timeout");
    assert!(ap.next_deadline(&state).is_some());
    ap.expire(&mut state, Instant::now() + Duration::from_secs(11));
    let res = rx.try_recv().expect("answered at the timeout");
    assert!(res.is_error && res.first_text().contains("still waiting for the user's approval"), "{}", res.first_text());
    assert!(state.runtime.mcp.pending.is_empty() && ap.next_deadline(&state).is_none());
    assert!(logged(&state, "timed out"));
    // An answer that comes after the timeout does nothing.
    state.runtime.mcp.answers.push((1, AiAnswer::AllowFolderAlways));
    assert!(ap.answers(&mut state).is_empty());
    assert!(state.settings.privacy.ai_extra_roots.is_empty());
}

#[test]
fn level_prompts_time_out_too() {
    let (_l, mut state) = setup();
    let mut ap = Approvals::default();
    let (r, rx) = request("launch_game", json!({}));
    assert!(ap.admit(&mut state, r).is_none());
    assert!(state.runtime.mcp.pending[0].folder.is_none());
    ap.expire(&mut state, Instant::now() + Duration::from_secs(600));
    assert!(rx.try_recv().unwrap().first_text().contains("still waiting for the user's approval"));
}

#[test]
fn the_ai_cannot_allow_folders_itself() {
    let (_l, mut state) = setup();
    let dir = temp_folder("self");
    let set = |state: &mut AppState, path: &str, value: Value| match tools::run(
        state,
        "set_setting",
        &json!({ "path": path, "value": value }),
    ) {
        Outcome::Done(r) => r,
        _ => panic!("set_setting answers at once"),
    };
    for v in [json!([dir.display().to_string()]), json!(dir.display().to_string())] {
        assert!(set(&mut state, "privacy.ai_extra_roots", v).is_error, "privacy settings are not settable over MCP");
    }
    for key in ["privacy.ai_auto_read_outside", "privacy.ai_allow_unc", "privacy.ai_prompt_timeout_secs"] {
        assert!(set(&mut state, key, json!(true)).is_error, "{key}");
    }
    assert!(state.settings.privacy.ai_extra_roots.is_empty());
    // Writing the settings file directly is a hard block, even inside the Hammer Pro data folder.
    let settings = hp_app::settings::Settings::default_path();
    let (_, g) = netsec::gate(&state, "export_obj", &json!({ "path": settings.display().to_string() }));
    assert!(matches!(g, Gate::Refuse(_)), "{g:?}");
    let log = hp_app::settings::Settings::config_dir().join("logs").join("ai-actions.log");
    let (_, g) = netsec::gate(&state, "export_obj", &json!({ "path": log.display().to_string() }));
    assert!(matches!(g, Gate::Refuse(_)), "the AI actions log is protected: {g:?}");
    // Answers for ids that are not waiting change nothing.
    let mut ap = Approvals::default();
    state.runtime.mcp.answers.push((42, AiAnswer::AllowFolderAlways));
    assert!(ap.answers(&mut state).is_empty());
    assert!(state.settings.privacy.ai_extra_roots.is_empty());
}

#[test]
fn auto_mode_still_prompts_for_folders() {
    let (_l, mut state) = setup();
    let dir = temp_folder("auto");
    let vmf = vmf_in(&dir);
    state.runtime.mcp.session_mode = Some(AiMode::Auto);
    let open = json!({ "path": vmf.display().to_string() });
    let write = json!({ "path": dir.join("out.obj").display().to_string() });
    assert!(matches!(netsec::gate(&state, "open_map", &open).1, Gate::AskFolder(_)));
    assert!(matches!(netsec::gate(&state, "export_obj", &write).1, Gate::AskFolder(_)));
    state.settings.privacy.ai_auto_read_outside = true;
    assert_eq!(netsec::gate(&state, "open_map", &open).1, Gate::Run, "the opt-in lets Auto open (read)");
    let g = netsec::gate(&state, "export_obj", &write).1;
    assert!(matches!(g, Gate::AskFolder(ref a) if a.verb == "create"), "writes still ask: {g:?}");
    state.runtime.mcp.session_mode = Some(AiMode::Levels);
    assert!(matches!(netsec::gate(&state, "open_map", &open).1, Gate::AskFolder(_)), "the opt-in is Auto only");
}

#[test]
fn allowing_the_folder_also_answers_a_level_ask() {
    let (_l, mut state) = setup();
    let dir = temp_folder("level");
    let mut ap = Approvals::default();
    let (r, _rx) = request("export_obj", json!({ "path": dir.join("a.obj").display().to_string() }));
    assert!(ap.admit(&mut state, r).is_none());
    assert!(state.runtime.mcp.pending[0].folder.is_some());
    answer(&mut state, AiAnswer::Allow);
    assert_eq!(ap.answers(&mut state).len(), 1, "one click, no second prompt");
    assert!(state.runtime.mcp.pending.is_empty());
}
#[test]
fn hard_blocks_stay_hard() {
    let (_l, mut state) = setup();
    let dir = temp_folder("hard");
    let granted = [dir.clone()];
    let refuse = |s: &AppState, tool: &str, path: String| {
        let (_, g) = netsec::gate_with(s, tool, &json!({ "path": path }), &granted);
        assert!(matches!(g, Gate::Refuse(_)), "{tool} {path}: {g:?}");
    };
    refuse(&state, "export_obj", format!("{}/../x.obj", dir.display()));
    refuse(&state, "export_obj", r"\\server\share\x.obj".into());
    refuse(&state, "export_obj", r"\\?\C:\x.obj".into());
    if cfg!(windows) {
        refuse(&state, "export_obj", r"C:relative.obj".into());
        let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        refuse(&state, "export_obj", format!(r"{windir}\x.obj"));
        refuse(&state, "open_map", format!(r"{windir}\x.vmf"));
        if let Ok(pf) = std::env::var("ProgramFiles") {
            refuse(&state, "export_obj", format!(r"{pf}\x.obj"));
            let (_, g) = netsec::gate(&state, "open_map", &json!({ "path": format!(r"{pf}\Some Game\a.vmf") }));
            assert!(matches!(g, Gate::AskFolder(_)), "reading under Program Files asks: {g:?}");
        }
        if let Ok(home) = std::env::var("USERPROFILE") {
            for sub in [r".ssh\id_ed25519", r".codex\config.toml", r".claude\settings.json", ".claude.json"] {
                refuse(&state, "export_obj", format!(r"{home}\{sub}"));
                refuse(&state, "open_map", format!(r"{home}\{sub}"));
            }
            // Protected even when the user allowed a parent folder.
            state.settings.privacy.ai_extra_roots.push(PathBuf::from(&home));
            refuse(&state, "export_obj", format!(r"{home}\.ssh\x"));
            state.settings.privacy.ai_extra_roots.clear();
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            refuse(&state, "export_obj", format!(r"{local}\Google\Chrome\User Data\Default\x"));
        }
    }
    // Network paths: refused unless the user allows them, then they ask.
    state.settings.privacy.ai_allow_unc = true;
    let (_, g) = netsec::gate(&state, "export_obj", &json!({ "path": r"\\server\share\x.obj" }));
    assert!(matches!(g, Gate::AskFolder(_)), "{g:?}");
    state.settings.privacy.ai_allow_unc = false;
    // Offline only refuses everything, even folders allowed once.
    let vmf = vmf_in(&dir).display().to_string();
    hp_net::set_offline(true);
    refuse(&state, "open_map", vmf.clone());
    hp_net::set_offline(false);
    // Deny stays Deny: no folder prompt for a level the user denied.
    state.settings.privacy.ai_levels.edit_map = AiChoice::Deny;
    let (_, g) = netsec::gate(&state, "open_map", &json!({ "path": vmf }));
    assert!(matches!(g, Gate::Refuse(_)), "{g:?}");
}

/// A real MCP client (through the stdio bridge) opens a VMF in a new folder:
/// the prompt appears with the client's name, and Allow once lets it open.
#[test]
fn real_mcp_open_map_in_a_new_folder_prompts_then_allow_works() {
    let (_l, mut state) = setup();
    let dir = temp_folder("real");
    let vmf = vmf_in(&dir);
    let reg = std::env::temp_dir().join(format!("hp_aiprompt_reg_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&reg);
    let mut config = ServerConfig::new("aiprompt");
    config.dir = reg.clone();
    config.tools = tools::all_definitions();
    let server = McpServer::start(config).expect("server");
    let path_text = vmf.display().to_string();
    let messages = vec![
        json!({"jsonrpc":"2.0","id":"init","method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"codex-mcp-client","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"open_map","arguments":{"path": path_text}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"open_map","arguments":{"path": path_text}}}),
    ];
    let client = std::thread::spawn(move || {
        let mut input = Vec::new();
        for m in &messages {
            hp_mcp::protocol::write_message(&mut input, m).unwrap();
        }
        let options = hp_mcp::bridge::BridgeOptions {
            dir: reg,
            pinned: None,
            call_timeout: Duration::from_secs(60),
            connect_timeout: Duration::from_secs(5),
            tools: super::tool_specs(),
        };
        let mut out = Vec::new();
        hp_mcp::bridge::run(std::io::Cursor::new(input), &mut out, options).unwrap();
        String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).collect::<Vec<_>>()
    });
    let mut ap = Approvals::default();
    let mut prompts = 0;
    let mut opened = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !client.is_finished() && Instant::now() < deadline {
        while let Some(req) = server.try_recv() {
            if let Some((req, _, _)) = ap.admit(&mut state, req) {
                req.respond(ToolResult::error("ran without a prompt"));
            }
        }
        if let Some(p) = state.runtime.mcp.pending.first().cloned() {
            prompts += 1;
            let ask = p.folder.expect("a folder prompt");
            assert_eq!(p.client, "Codex", "the prompt names the AI app");
            assert_eq!(ask.verb, "open");
            assert_eq!(ask.paths, vec![vmf.clone()]);
            // First prompt: Allow once (what the button sends). Second: Deny.
            let a = if prompts == 1 { AiAnswer::Allow } else { AiAnswer::Deny };
            state.runtime.mcp.answers.push((p.id, a));
            for (req, _, go) in ap.answers(&mut state) {
                assert_eq!(go, Go::Run("allowed by user"));
                match tools::run(&mut state, &req.name, &req.arguments) {
                    Outcome::App(AppOp::Open(path)) => {
                        opened.push(path.clone());
                        req.respond(ToolResult::text(format!("opened {}", path.display())));
                    }
                    _ => req.respond(ToolResult::error("open_map did not ask to open the file")),
                }
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let answers = client.join().unwrap();
    let get = |id: i64| answers.iter().find(|a| a["id"] == json!(id)).cloned().expect("answer");
    let first = get(1);
    assert_ne!(first["result"]["isError"], json!(true), "{first}");
    assert!(first.to_string().contains("opened"), "{first}");
    let second = get(2);
    assert_eq!(second["result"]["isError"], json!(true));
    assert!(second.to_string().contains("denied by the user"), "{second}");
    assert_eq!(prompts, 2, "allow once is once: the second call asks again");
    assert_eq!(opened, vec![vmf]);
    assert!(state.settings.privacy.ai_extra_roots.is_empty());
}