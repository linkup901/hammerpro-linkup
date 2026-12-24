//! CSEET: the privacy settings tripwire. Temporary folders and temporary settings files only.

use std::path::{Path, PathBuf};

use super::*;
use crate::settings::{AiChoice, AiMode};
use crate::settings_sync::SettingsSync;

struct Dir(PathBuf);

impl Dir {
    /// A folder with the settings file of a window that ran and closed.
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("hp_privseen_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = Dir(dir);
        let mut s = Settings { language_chosen: true, ..Settings::default() };
        s.migrate();
        s.save(&d.file()).unwrap();
        Settings::load_or_default(&d.file()).save(&d.file()).unwrap();
        d
    }

    fn file(&self) -> PathBuf {
        self.0.join("settings.toml")
    }

    fn record(&self) -> PathBuf {
        self.0.join("settings.privacy-seen.toml")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A window starts: its settings, its sync and its tripwire.
fn window(path: &Path) -> (Settings, SettingsSync, SeenRuntime) {
    let (settings, sync) = SettingsSync::load(path);
    let seen = SeenRuntime::start(path, &settings, Mode::Window);
    (settings, sync, seen)
}

/// The user changes something in this window's Settings; the window records and saves it at its next frame.
fn in_settings_ui(w: &mut (Settings, SettingsSync, SeenRuntime), edit: impl FnOnce(&mut Settings)) {
    let before = watched(&w.0);
    edit(&mut w.0);
    w.2.user_edit(&before, &w.0);
    assert!(w.2.tick(&w.0), "a change in the Settings UI is saved at once");
    w.1.save(&mut w.0).unwrap();
}

/// Something that is not a Hammer Pro window's Settings rewrites the file.
fn edit_file(path: &Path, edit: impl FnOnce(&mut Settings)) {
    let mut s = Settings::load_or_default(path);
    edit(&mut s);
    s.save(path).unwrap();
}

fn on_disk(path: &Path) -> Settings {
    Settings::load_or_default(path)
}

fn keys(changes: &[Change]) -> Vec<&str> {
    changes.iter().map(|c| c.key.as_str()).collect()
}

fn text(v: &str) -> Value {
    Value::String(v.to_owned())
}

#[test]
fn the_record_lies_beside_the_settings_under_a_protected_name() {
    let p = record_path(Path::new("C:/x/HammerPro/settings.toml"));
    assert_eq!(p, Path::new("C:/x/HammerPro/settings.privacy-seen.toml"));
    let name = p.file_name().unwrap().to_string_lossy().to_lowercase();
    assert!(name.starts_with("settings") && name.contains(".toml"), "netsec.rs protects settings*.toml*");
    for table in WATCHED {
        assert!(crate::settings_sync::HELD.iter().any(|h| h.len() == 1 && h[0] == *table), "{table} is never taken in while running");
    }
    let w = watched(&Settings::default());
    for key in [
        "privacy.offline_only",
        "privacy.allow_lan_collab",
        "privacy.ai_mode",
        "privacy.ai_levels.read_only",
        "privacy.ai_levels.edit_map",
        "privacy.ai_levels.compile",
        "privacy.ai_levels.write_files",
        "privacy.ai_levels.run_programs",
        "privacy.ai_extra_roots",
        "privacy.ai_auto_read_outside",
        "privacy.ai_allow_unc",
        "privacy.ai_prompt_timeout_secs",
        "mcp.start_with_app",
    ] {
        assert!(w.contains_key(key), "{key} is watched");
    }
    assert!(w.keys().all(|k| k.starts_with("privacy.") || k.starts_with("mcp.")), "nothing of game or mod_profiles");
}

#[test]
fn the_first_run_records_silently() {
    let dir = Dir::new("first");
    edit_file(&dir.file(), |s| s.privacy.ai_mode = AiMode::Auto);
    assert!(!dir.record().exists());
    let (_, _, seen) = window(&dir.file());
    assert!(!seen.asks() && seen.pending().is_empty(), "no warning on the first run");
    assert!(dir.record().is_file(), "the current values are recorded");
    let rec = read_record(&dir.record()).unwrap();
    assert_eq!(rec["privacy.ai_mode"], text("auto"));
    assert_eq!(rec, watched(&on_disk(&dir.file())));
    // And the next start is silent too.
    assert!(!window(&dir.file()).2.asks());
}

#[test]
fn a_change_in_the_settings_ui_updates_the_record_and_does_not_warn() {
    let dir = Dir::new("ui");
    let mut a = window(&dir.file());
    in_settings_ui(&mut a, |s| {
        s.privacy.ai_levels.write_files = AiChoice::Allow;
        s.mcp.start_with_app = true;
    });
    let rec = read_record(&dir.record()).unwrap();
    assert_eq!(rec["privacy.ai_levels.write_files"], text("allow"));
    assert_eq!(rec["mcp.start_with_app"], Value::Boolean(true));
    assert_eq!(on_disk(&dir.file()).privacy.ai_levels.write_files, AiChoice::Allow);
    let (s, _, seen) = window(&dir.file());
    assert!(s.mcp.start_with_app && !seen.asks(), "{:?}", seen.pending());
    // A frame in which the user changed nothing writes nothing.
    let stamp = std::fs::read_to_string(dir.record()).unwrap();
    let before = watched(&a.0);
    a.2.user_edit(&before, &a.0);
    assert!(!a.2.tick(&a.0));
    assert_eq!(std::fs::read_to_string(dir.record()).unwrap(), stamp);
}

#[test]
fn an_edit_of_the_file_warns_with_was_and_now() {
    let dir = Dir::new("file");
    drop(window(&dir.file()));
    edit_file(&dir.file(), |s| {
        s.privacy.ai_mode = AiMode::Auto;
        s.privacy.ai_levels.run_programs = AiChoice::Allow;
        s.privacy.ai_extra_roots.push(PathBuf::from("C:/"));
        s.privacy.ai_allow_unc = true;
        s.privacy.ai_prompt_timeout_secs = 600;
        s.privacy.offline_only = true;
        s.mcp.start_with_app = true;
        // Not watched.
        s.edit.snap_to_grid = !s.edit.snap_to_grid;
    });
    let (_, _, seen) = window(&dir.file());
    assert!(seen.asks());
    assert_eq!(
        keys(seen.pending()),
        [
            "mcp.start_with_app",
            "privacy.ai_allow_unc",
            "privacy.ai_extra_roots",
            "privacy.ai_levels.run_programs",
            "privacy.ai_mode",
            "privacy.ai_prompt_timeout_secs",
            "privacy.offline_only",
        ]
    );
    let mode = seen.pending().iter().find(|c| c.key == "privacy.ai_mode").unwrap();
    assert_eq!((&mode.was, &mode.now), (&text("levels"), &text("auto")));
    let timeout = seen.pending().iter().find(|c| c.key == "privacy.ai_prompt_timeout_secs").unwrap();
    assert_eq!((&timeout.was, &timeout.now), (&Value::Integer(50), &Value::Integer(600)));
    let line = console_line(seen.pending());
    assert!(line.contains("privacy.ai_mode: \"levels\" -> \"auto\""), "{line}");
    // Looking is not confirming: the record is as it was, and the next start asks again.
    assert_eq!(read_record(&dir.record()).unwrap()["privacy.ai_mode"], text("levels"));
    assert_eq!(window(&dir.file()).2.pending().len(), 7);
}

#[test]
fn keep_records_the_new_values() {
    let dir = Dir::new("keep");
    drop(window(&dir.file()));
    edit_file(&dir.file(), |s| {
        s.privacy.ai_mode = AiMode::Ask;
        s.privacy.allow_lan_collab = true;
    });
    let file_before = std::fs::read_to_string(dir.file()).unwrap();
    let (s, _, mut seen) = window(&dir.file());
    assert_eq!(seen.pending().len(), 2);
    seen.keep(&s);
    assert!(!seen.asks());
    let rec = read_record(&dir.record()).unwrap();
    assert_eq!(rec["privacy.ai_mode"], text("ask"));
    assert_eq!(rec["privacy.allow_lan_collab"], Value::Boolean(true));
    assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), file_before, "keeping does not touch the settings");
    assert_eq!(s.privacy.ai_mode, AiMode::Ask);
    assert!(!window(&dir.file()).2.asks(), "confirmed: no warning at the next start");
}

#[test]
fn put_back_restores_saves_and_records() {
    let dir = Dir::new("back");
    let mut a = window(&dir.file());
    in_settings_ui(&mut a, |s| s.privacy.ai_levels.compile = AiChoice::Ask);
    drop(a);
    edit_file(&dir.file(), |s| {
        s.privacy.ai_levels.compile = AiChoice::Allow;
        s.privacy.ai_mode = AiMode::Auto;
        s.privacy.ai_extra_roots = vec![PathBuf::from("C:/"), PathBuf::from("D:/x")];
        s.mcp.start_with_app = true;
        s.view.fov_deg += 5.0;
    });
    let fov = on_disk(&dir.file()).view.fov_deg;
    let (mut s, mut sync, mut seen) = window(&dir.file());
    assert_eq!(s.privacy.ai_mode, AiMode::Auto, "until the user answers the file's values are in use");
    let restored = seen.put_back(&mut s).unwrap();
    assert_eq!(restored.len(), 4);
    assert!(!seen.asks());
    assert_eq!(s.privacy.ai_mode, AiMode::Levels);
    assert_eq!(s.privacy.ai_levels.compile, AiChoice::Ask, "the value the user set, not the default");
    assert!(s.privacy.ai_extra_roots.is_empty() && !s.mcp.start_with_app);
    assert!(sync.save(&mut s).unwrap().written);
    let disk = on_disk(&dir.file());
    assert_eq!(disk.privacy, s.privacy);
    assert_eq!(disk.privacy.ai_levels.compile, AiChoice::Ask);
    assert!(!disk.mcp.start_with_app);
    assert_eq!(disk.view.fov_deg, fov, "what else the file says stays");
    assert_eq!(read_record(&dir.record()).unwrap(), watched(&disk));
    assert!(!window(&dir.file()).2.asks());
}

#[test]
fn put_back_leaves_what_this_run_changed_itself() {
    let dir = Dir::new("backown");
    drop(window(&dir.file()));
    edit_file(&dir.file(), |s| {
        s.privacy.ai_mode = AiMode::Auto;
        s.privacy.ai_allow_unc = true;
    });
    let (mut s, _, mut seen) = window(&dir.file());
    // As --offline does after the file was read: nothing to do with the two changes.
    s.privacy.offline_only = true;
    // And this run moved one of the two itself.
    s.privacy.ai_mode = AiMode::Ask;
    let restored = seen.put_back(&mut s).unwrap();
    assert_eq!(keys(&restored), ["privacy.ai_allow_unc"]);
    assert!(!s.privacy.ai_allow_unc && s.privacy.offline_only);
    assert_eq!(s.privacy.ai_mode, AiMode::Ask);
    assert_eq!(read_record(&dir.record()).unwrap()["privacy.ai_mode"], text("levels"), "not confirmed by anybody");
}

#[test]
fn a_record_that_does_not_read_as_settings_changes_nothing() {
    let dir = Dir::new("badrec");
    drop(window(&dir.file()));
    let rec = std::fs::read_to_string(dir.record()).unwrap().replace("ai_mode = \"levels\"", "ai_mode = \"everything\"");
    std::fs::write(dir.record(), rec).unwrap();
    let (mut s, _, mut seen) = window(&dir.file());
    assert_eq!(keys(seen.pending()), ["privacy.ai_mode"]);
    let before = s.clone();
    assert!(seen.put_back(&mut s).is_err());
    assert!(s == before && seen.asks(), "nothing changed and the warning stays");
    seen.keep(&s);
    assert!(!window(&dir.file()).2.asks());
}

#[test]
fn a_run_that_never_saves_writes_nothing() {
    let dir = Dir::new("nosave");
    let (settings, _) = SettingsSync::load(&dir.file());
    // No record yet: none is made.
    let seen = SeenRuntime::start(&dir.file(), &settings, Mode::ReadOnly);
    assert!(!dir.record().exists() && seen.pending().is_empty() && !seen.asks());
    assert_eq!(seen.report()["changed"], false);
    // --script, --screenshot, --bench-open: not even looked at.
    let seen = SeenRuntime::start(&dir.file(), &Settings::default(), Mode::Unchecked);
    assert!(!dir.record().exists());
    assert_eq!(seen.report()["checked"], false);

    drop(window(&dir.file()));
    edit_file(&dir.file(), |s| s.privacy.ai_mode = AiMode::Auto);
    let record = std::fs::read(dir.record()).unwrap();
    let (mut s, _) = SettingsSync::load(&dir.file());
    let mut seen = SeenRuntime::start(&dir.file(), &s, Mode::ReadOnly);
    assert!(!seen.asks(), "no dialog in a run that could not save the answer");
    assert_eq!(keys(seen.pending()), ["privacy.ai_mode"], "but it is known, for the console and get_ai_permissions");
    let r = seen.report();
    assert!(r["checked"] == true && r["changed"] == true, "{r}");
    assert_eq!(r["settings"][0]["setting"], "privacy.ai_mode");
    assert_eq!(r["settings"][0]["last_confirmed_by_user"], "levels");
    assert_eq!(r["settings"][0]["now"], "auto");
    assert!(r["note"].as_str().unwrap().contains("no MCP tool can"), "{r}");
    // Whatever happens in such a run, the record stays byte for byte.
    let before = watched(&s);
    s.privacy.offline_only = true;
    seen.user_edit(&before, &s);
    assert!(!seen.tick(&s));
    seen.keep(&s);
    assert!(seen.put_back(&mut s).unwrap().is_empty());
    assert_eq!(std::fs::read(dir.record()).unwrap(), record);
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 2, "settings.toml and the record, nothing else");
}

#[test]
fn a_change_in_window_a_does_not_warn_when_window_b_starts() {
    let dir = Dir::new("ab");
    let mut a = window(&dir.file());
    // B runs already, with the old values.
    let mut b = window(&dir.file());
    in_settings_ui(&mut a, |s| {
        s.privacy.ai_levels.run_programs = AiChoice::Deny;
        s.privacy.ai_extra_roots.push(PathBuf::from("D:/maps"));
    });
    let (s, _, seen) = window(&dir.file());
    assert!(!seen.asks(), "{:?}", seen.pending());
    assert_eq!(s.privacy.ai_levels.run_programs, AiChoice::Deny);
    // B never took the held keys in; it changes something else and closes: A's choice stays, nothing to ask.
    b.0.edit.snap_to_grid = !b.0.edit.snap_to_grid;
    b.1.save(&mut b.0).unwrap();
    assert_eq!(b.0.privacy.ai_levels.run_programs, AiChoice::Ask, "held back in the running window");
    assert_eq!(on_disk(&dir.file()).privacy.ai_levels.run_programs, AiChoice::Deny);
    assert!(!window(&dir.file()).2.asks());
    // Then the user changes another privacy setting in B: only that key goes to the file and to the record.
    in_settings_ui(&mut b, |s| s.privacy.ai_prompt_timeout_secs = 120);
    let disk = on_disk(&dir.file());
    assert_eq!(disk.privacy.ai_levels.run_programs, AiChoice::Deny);
    assert_eq!(disk.privacy.ai_prompt_timeout_secs, 120);
    assert_eq!(read_record(&dir.record()).unwrap(), watched(&disk));
    assert!(!window(&dir.file()).2.asks());
}

#[test]
fn only_what_the_user_changed_is_confirmed() {
    let dir = Dir::new("perkey");
    drop(window(&dir.file()));
    edit_file(&dir.file(), |s| {
        s.privacy.ai_mode = AiMode::Auto;
        s.privacy.ai_allow_unc = true;
    });
    let mut w = window(&dir.file());
    assert_eq!(w.2.pending().len(), 2);
    // The user opens Settings and changes another key, then one of the two asked about.
    in_settings_ui(&mut w, |s| s.privacy.allow_lan_collab = true);
    assert_eq!(w.2.pending().len(), 2, "changing something else confirms nothing");
    assert_eq!(read_record(&dir.record()).unwrap()["privacy.ai_mode"], text("levels"));
    in_settings_ui(&mut w, |s| s.privacy.ai_mode = AiMode::Ask);
    assert_eq!(keys(w.2.pending()), ["privacy.ai_allow_unc"], "the user decided that one themselves");
    let again = window(&dir.file());
    assert_eq!(keys(again.2.pending()), ["privacy.ai_allow_unc"]);
}

#[test]
fn nothing_is_recorded_while_an_ai_app_drives_the_window() {
    let dir = Dir::new("ai");
    let mut w = window(&dir.file());
    let record = std::fs::read(dir.record()).unwrap();
    // ui_click on the Settings page: the window saves the change as always, but it is not the user's own.
    w.2.ai_drives();
    assert!(w.2.ai_driving());
    let before = watched(&w.0);
    w.0.privacy.ai_mode = AiMode::Auto;
    w.2.user_edit(&before, &w.0);
    assert!(!w.2.tick(&w.0));
    w.1.save(&mut w.0).unwrap();
    assert_eq!(std::fs::read(dir.record()).unwrap(), record);
    // A change that was noted just before the AI input arrived is dropped too.
    w.2.ai_until = None;
    let before = watched(&w.0);
    w.0.privacy.ai_allow_unc = true;
    w.2.user_edit(&before, &w.0);
    w.2.ai_drives();
    assert!(!w.2.tick(&w.0));
    w.1.save(&mut w.0).unwrap();
    assert_eq!(std::fs::read(dir.record()).unwrap(), record);
    let (_, _, seen) = window(&dir.file());
    assert_eq!(keys(seen.pending()), ["privacy.ai_allow_unc", "privacy.ai_mode"], "so the next start asks");
}

#[test]
fn old_and_broken_records() {
    let dir = Dir::new("oldrec");
    drop(window(&dir.file()));
    // A record of a build that did not know a key: the key counts as recorded at its default.
    let rec: String = std::fs::read_to_string(dir.record())
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with("ai_allow_unc"))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(dir.record(), &rec).unwrap();
    assert!(!read_record(&dir.record()).unwrap().contains_key("privacy.ai_allow_unc"));
    assert!(!window(&dir.file()).2.asks());
    edit_file(&dir.file(), |s| s.privacy.ai_allow_unc = true);
    let (s, _, mut seen) = window(&dir.file());
    assert_eq!(keys(seen.pending()), ["privacy.ai_allow_unc"]);
    assert_eq!(seen.pending()[0].was, Value::Boolean(false));
    seen.keep(&s);
    assert_eq!(read_record(&dir.record()).unwrap()["privacy.ai_allow_unc"], Value::Boolean(true));
    // A record that is not TOML is as good as none: written again, silently.
    std::fs::write(dir.record(), "this is [not toml").unwrap();
    assert!(!window(&dir.file()).2.asks());
    assert_eq!(read_record(&dir.record()).unwrap(), watched(&on_disk(&dir.file())));
    assert!(std::fs::read_to_string(dir.record()).unwrap().starts_with("# Written by Hammer Pro"));
}
