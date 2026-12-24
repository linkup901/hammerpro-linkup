//! CSEET: AI tools and the privacy settings tripwire (`hp_app::settings_sync::privacy_seen`). No MCP path writes
//! the record of what the user confirmed, reaches its file, or answers the warning. Temporary folders only; the
//! real settings folder is only named, never read or written.

use std::path::PathBuf;

use hp_app::runtime::AiAnswer;
use hp_app::settings::{AiMode, Settings};
use hp_app::settings_sync::privacy_seen::{Mode, SeenRuntime, record_path};
use serde_json::json;

use super::netsec::{self, Gate};
use super::tools::{Outcome, run};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("hp_mcp_privseen_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("settings.toml")
    }

    fn record(&self) -> Vec<u8> {
        std::fs::read(self.0.join("settings.privacy-seen.toml")).unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A window whose (temporary) settings file says what the user confirmed.
fn window(dir: &Dir) -> hp_app::AppState {
    let mut state = hp_app::testing::test_state();
    let s = Settings { language_chosen: true, ..Settings::default() };
    s.save(&dir.file()).unwrap();
    state.settings = Settings::load_or_default(&dir.file());
    state.runtime.settings_sync.seen = SeenRuntime::start(&dir.file(), &state.settings, Mode::Window);
    state
}

fn call(state: &mut hp_app::AppState, name: &str, v: serde_json::Value) -> Result<serde_json::Value, String> {
    match run(state, name, &v) {
        Outcome::Done(r) if r.is_error => Err(r.first_text().to_owned()),
        Outcome::Done(r) => Ok(r.structured.clone().unwrap_or_else(|| serde_json::from_str(r.first_text()).unwrap())),
        _ => panic!("{name}: not answered at once"),
    }
}

/// An AI app asks to open a map in a folder outside the allowed ones and "Always allow this folder" is clicked.
fn always_allow(state: &mut hp_app::AppState, folder: &std::path::Path) {
    let vmf = folder.join("outside.vmf");
    std::fs::write(&vmf, "versioninfo\n{\n}\n").unwrap();
    let mut ap = super::approvals::Approvals::default();
    let (mut r, _rx) = hp_mcp::server::ToolRequest::new("open_map", json!({ "path": vmf.display().to_string() }));
    r.client = Some("codex-mcp-client".into());
    assert!(ap.admit(state, r).is_none(), "waits for the user");
    let id = state.runtime.mcp.pending.first().expect("a folder prompt").id;
    state.runtime.mcp.answers.push((id, AiAnswer::AllowFolderAlways));
    assert_eq!(ap.answers(state).len(), 1);
    assert!(state.settings.privacy.ai_extra_roots.iter().any(|r| r == folder), "the folder is allowed in this window");
}

#[test]
fn always_allow_this_folder_is_recorded_when_the_user_clicked_it() {
    let _l = hp_net::test_lock();
    hp_net::set_offline(false);
    let (dir, outside) = (Dir::new("folder"), Dir::new("folder_out"));
    let mut state = window(&dir);
    let record = dir.record();
    always_allow(&mut state, &outside.0);
    assert!(state.runtime.settings_sync.seen.tick(&state.settings), "the user's click: recorded, saved at once");
    let text = String::from_utf8(dir.record()).unwrap();
    assert!(dir.record() != record && text.contains("folder_out"), "{text}");

    // The same click made through ui_click by an AI app allows the folder in this window as before, but it is
    // not the user's choice: the record stays, and the next start asks about the folder.
    let (dir, outside) = (Dir::new("folder_ai"), Dir::new("folder_ai_out"));
    let mut state = window(&dir);
    let record = dir.record();
    state.runtime.settings_sync.seen.ai_drives();
    always_allow(&mut state, &outside.0);
    assert!(!state.runtime.settings_sync.seen.tick(&state.settings));
    assert_eq!(dir.record(), record);
}

#[test]
fn mcp_file_tools_are_refused_on_the_record() {
    let _l = hp_net::test_lock();
    hp_net::set_offline(false);
    let mut state = hp_app::testing::test_state();
    // As permissive as the user can make it: Auto, and the settings folder itself allowed.
    state.settings.privacy.ai_mode = AiMode::Auto;
    state.settings.privacy.ai_extra_roots.push(Settings::config_dir());
    let record = record_path(&Settings::default_path());
    assert_eq!(record.file_name().unwrap(), "settings.privacy-seen.toml");
    assert_eq!(record.parent(), Settings::default_path().parent(), "beside settings.toml");
    // What a save of the record leaves for a moment, and what somebody might rename it to.
    let others = [
        record.with_extension("toml.4242.tmp"),
        record.with_file_name("SETTINGS.PRIVACY-SEEN.TOML"),
        record.with_file_name("settings.privacy-seen.toml.bak"),
    ];
    for path in std::iter::once(&record).chain(&others) {
        for write in [true, false] {
            assert!(netsec::protected(path, write, &[]).is_some(), "{} write={write}", path.display());
            assert!(netsec::protected(path, write, &[Settings::config_dir()]).is_some(), "no exemption lifts it");
        }
        for tool in ["save_map", "export_obj", "open_map"] {
            match netsec::gate(&state, tool, &json!({ "path": path })).1 {
                Gate::Refuse(why) => assert!(why.contains("Hammer Pro's own settings"), "{tool}: {why}"),
                other => panic!("{tool} on {} must be refused, got {other:?}", path.display()),
            }
        }
    }
}

#[test]
fn set_setting_cannot_write_the_record() {
    let _lang = hp_app::testing::lang_lock();
    let dir = Dir::new("set");
    let mut state = window(&dir);
    let record = dir.record();
    let privacy = state.settings.privacy.clone();
    for (path, value) in [
        ("privacy.ai_mode", json!("auto")),
        ("privacy.offline_only", json!(true)),
        ("privacy.ai_levels.run_programs", json!("allow")),
        ("privacy.ai_extra_roots", json!(["C:/"])),
        ("privacy.ai_allow_unc", json!(true)),
        ("privacy.ai_prompt_timeout_secs", json!(600)),
        ("mcp.start_with_app", json!(true)),
    ] {
        let e = call(&mut state, "set_setting", json!({ "path": path, "value": value }));
        assert!(e.is_err(), "{path} must be refused: {e:?}");
    }
    assert_eq!(state.settings.privacy, privacy);
    assert!(!state.settings.mcp.start_with_app);
    assert!(!state.runtime.settings_sync.seen.tick(&state.settings), "nothing for the record");
    assert_eq!(dir.record(), record);

    // A setting set_setting may change goes through, and the record is not touched by it.
    let ctx = egui::Context::default();
    let mut new = state.settings.clone();
    new.edit.snap_to_grid = !new.edit.snap_to_grid;
    let r = super::tools_settings::apply(&mut state, &ctx, new.clone(), "edit.snap_to_grid", json!(new.edit.snap_to_grid));
    assert!(!r.is_error, "{}", r.first_text());
    assert!(!state.runtime.settings_sync.seen.tick(&state.settings));
    assert_eq!(dir.record(), record);

    // Even if a tool did get a privacy value into the live settings (none can: this hands it to the code behind
    // set_setting directly), that is not a change in the user interface. The record keeps what the user
    // confirmed, so the next start asks.
    let mut new = state.settings.clone();
    new.privacy.ai_mode = AiMode::Auto;
    let _ = super::tools_settings::apply(&mut state, &ctx, new, "privacy.ai_mode", json!("auto"));
    assert!(!state.runtime.settings_sync.seen.tick(&state.settings));
    assert_eq!(dir.record(), record);
    let mut file = Settings::load_or_default(&dir.file());
    file.privacy.ai_mode = AiMode::Auto;
    file.save(&dir.file()).unwrap();
    let next = SeenRuntime::start(&dir.file(), &Settings::load_or_default(&dir.file()), Mode::Window);
    assert!(next.asks(), "the tripwire fires at the next start");
}

#[test]
fn get_ai_permissions_says_so_and_no_tool_answers_the_warning() {
    let _lang = hp_app::testing::lang_lock();
    let dir = Dir::new("report");
    let mut state = window(&dir);
    let r = call(&mut state, "get_ai_permissions", json!({})).unwrap();
    let c = &r["changed_outside_settings_ui"];
    assert!(c["checked"] == true && c["changed"] == false, "{c}");
    assert_eq!(c["settings"], json!([]));

    // The file is edited behind the user's back; the next window finds it.
    let mut file = Settings::load_or_default(&dir.file());
    file.privacy.ai_levels.run_programs = hp_app::settings::AiChoice::Allow;
    file.mcp.start_with_app = true;
    file.save(&dir.file()).unwrap();
    state.settings = Settings::load_or_default(&dir.file());
    state.runtime.settings_sync.seen = SeenRuntime::start(&dir.file(), &state.settings, Mode::Window);
    let record = dir.record();
    let r = call(&mut state, "get_ai_permissions", json!({})).unwrap();
    let c = &r["changed_outside_settings_ui"];
    assert!(c["checked"] == true && c["changed"] == true, "{c}");
    assert_eq!(
        c["settings"],
        json!([
            { "setting": "mcp.start_with_app", "last_confirmed_by_user": false, "now": true },
            { "setting": "privacy.ai_levels.run_programs", "last_confirmed_by_user": "ask", "now": "allow" },
        ])
    );
    assert!(c["note"].as_str().unwrap().contains("no MCP tool can"), "{c}");
    // Reading it any number of times answers nothing.
    assert!(state.runtime.settings_sync.seen.asks());
    assert_eq!(dir.record(), record);

    // A run that never saves reports the same and never asks; an automated run is not checked.
    state.runtime.settings_sync.seen = SeenRuntime::start(&dir.file(), &state.settings, Mode::ReadOnly);
    let r = call(&mut state, "get_ai_permissions", json!({})).unwrap();
    let c = &r["changed_outside_settings_ui"];
    assert!(c["changed"] == true && c["note"].as_str().unwrap().contains("--no-save-settings"), "{c}");
    assert!(!state.runtime.settings_sync.seen.asks());
    state.runtime.settings_sync.seen = SeenRuntime::default();
    let r = call(&mut state, "get_ai_permissions", json!({})).unwrap();
    assert_eq!(r["changed_outside_settings_ui"]["checked"], false);
    assert_eq!(dir.record(), record);

    // No tool, and no argument of a tool, is about confirming, keeping or dismissing it.
    for spec in super::tools::all_specs() {
        let n = spec.name;
        for word in ["privacy_seen", "confirm_privacy", "keep_new", "put_back", "dismiss_privacy", "acknowledge_privacy"] {
            assert!(!n.contains(word), "{n}: AI apps must not get a way to answer the privacy warning");
        }
    }
}
