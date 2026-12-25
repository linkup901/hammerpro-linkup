//! CSEET: two (or more) Hammer Pro windows on one settings file. Temporary folders only.

use std::path::{Path, PathBuf};

use super::*;
use crate::mod_profiles::ModProfile;
use crate::settings::AiMode;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("hp_setsync_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("settings.toml")
    }

    /// A settings file as a window that just closed left it.
    fn with(name: &str, edit: impl FnOnce(&mut Settings)) -> Dir {
        let dir = Dir::new(name);
        let mut s = Settings { language_chosen: true, ..Settings::default() };
        edit(&mut s);
        s.migrate();
        s.save(&dir.file()).unwrap();
        // Once through a load, as the file of a window that ran.
        on_disk(&dir.file()).save(&dir.file()).unwrap();
        dir
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(path: &Path) -> (Settings, SettingsSync) {
    SettingsSync::load(path)
}

fn on_disk(path: &Path) -> Settings {
    Settings::load_or_default(path)
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn a_switch_turned_off_in_one_window_stays_off_when_another_closes() {
    let dir = Dir::with("off", |_| {});
    let path = dir.file();
    let (mut a, mut sa) = open(&path);
    let (mut b, mut sb) = open(&path);
    assert!(a.transitions.suggest_pairs && b.transitions.suggest_pairs);

    a.transitions.suggest_pairs = false;
    assert!(sa.save(&mut a).unwrap().written);
    assert!(!on_disk(&path).transitions.suggest_pairs);

    // B still has it on in memory, changed nothing and closes.
    let saved = sb.save(&mut b).unwrap();
    assert!(!saved.written, "a window that changed nothing does not write");
    assert!(saved.taken_in && !b.transitions.suggest_pairs, "and it took A's change in");
    assert!(!on_disk(&path).transitions.suggest_pairs, "the switch stays off");
}

#[test]
fn both_windows_changes_survive_also_in_a_table_that_was_never_written() {
    let dir = Dir::with("both", |_| {});
    let path = dir.file();
    assert!(!text(&path).contains("[transitions]"), "the table is at its defaults: not in the file");
    let (mut a, mut sa) = open(&path);
    let (mut b, mut sb) = open(&path);

    a.transitions.suggest_pairs = false;
    sa.save(&mut a).unwrap();
    // B never looked at the file again and changes other keys: one in the same table, one elsewhere.
    b.transitions.live_pair_checks = false;
    b.edit.grid_size = 8.0;
    assert!(sb.save(&mut b).unwrap().written);

    let d = on_disk(&path);
    assert!(!d.transitions.suggest_pairs, "A's switch");
    assert!(!d.transitions.live_pair_checks, "B's switch in the same table");
    assert_eq!(d.edit.grid_size, 8.0, "B's other change");
    // A closes without a change: nothing is put back.
    assert!(!sa.save(&mut a).unwrap().written);
    assert_eq!(on_disk(&path), d);
    assert_eq!(a.edit.grid_size, 8.0);
}

#[test]
fn a_window_that_changed_nothing_leaves_the_file_alone() {
    let dir = Dir::with("untouched", |s| s.view.fov_deg = 100.0);
    let path = dir.file();
    let before = (text(&path), std::fs::metadata(&path).unwrap().modified().unwrap());
    let (mut a, mut sa) = open(&path);
    std::thread::sleep(Duration::from_millis(30));
    for _ in 0..3 {
        assert_eq!(sa.save(&mut a).unwrap(), Saved { written: false, taken_in: false });
    }
    assert_eq!(text(&path), before.0);
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), before.1, "not even rewritten the same");
    assert!(!dir.0.read_dir().unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".tmp")));
}

#[test]
fn the_same_key_changed_in_both_windows_goes_to_the_last_writer() {
    let dir = Dir::with("last", |_| {});
    let path = dir.file();
    let (mut a, mut sa) = open(&path);
    let (mut b, mut sb) = open(&path);
    a.view.fov_deg = 100.0;
    b.view.fov_deg = 110.0;
    sa.save(&mut a).unwrap();
    assert!(!sb.poll(&mut b), "B changed it too: its own value stays");
    assert_eq!(b.view.fov_deg, 110.0);
    sb.save(&mut b).unwrap();
    assert_eq!(on_disk(&path).view.fov_deg, 110.0);
    assert!(sa.poll(&mut a) && a.view.fov_deg == 110.0, "A did not change it again: it follows");
    assert!(!sa.save(&mut a).unwrap().written);
}

#[test]
fn a_change_made_elsewhere_is_taken_in_while_running() {
    let dir = Dir::with("live", |_| {});
    let path = dir.file();
    let (mut b, mut sb) = open(&path);
    assert!(!sb.poll(&mut b), "nothing changed yet");
    b.edit.grid_size = 4.0; // B's own unsaved change

    // Another window saves, then somebody edits the file by hand.
    let (mut a, mut sa) = open(&path);
    a.transitions.suggest_pairs = false;
    sa.save(&mut a).unwrap();
    assert!(sb.poll(&mut b));
    assert!(!b.transitions.suggest_pairs);
    let by_hand = text(&path).replace("fov_deg = ", "fov_deg = 101.5 # was ");
    assert_ne!(by_hand, text(&path));
    std::fs::write(&path, by_hand).unwrap();
    assert!(sb.poll(&mut b));
    assert_eq!(b.view.fov_deg, 101.5);
    assert_eq!(b.edit.grid_size, 4.0, "its own change is still there");
    assert!(!sb.poll(&mut b), "taken in once");

    // A file caught half way (not TOML) or emptied is left for the next change.
    let good = text(&path);
    std::fs::write(&path, "[view\nfov_deg = ").unwrap();
    assert!(!sb.poll(&mut b));
    std::fs::write(&path, "").unwrap();
    assert!(!sb.poll(&mut b));
    assert_eq!(b.view.fov_deg, 101.5);
    std::fs::write(&path, good).unwrap();
    sb.save(&mut b).unwrap();
    let d = on_disk(&path);
    assert!(d.edit.grid_size == 4.0 && d.view.fov_deg == 101.5 && !d.transitions.suggest_pairs);
}

#[test]
fn the_watcher_wakes_the_window_when_the_file_changed() {
    let dir = Dir::with("watch", |_| {});
    let path = dir.file();
    let (mut b, mut sb) = open(&path);
    let (tx, rx) = std::sync::mpsc::channel();
    sb.watch(move || {
        let _ = tx.send(());
    });
    assert!(!sb.changed());
    let (mut a, mut sa) = open(&path);
    a.view.fov_deg = 77.0;
    sa.save(&mut a).unwrap();
    rx.recv_timeout(Duration::from_secs(20)).expect("the watcher saw the file change");
    assert!(sb.changed() && !sb.changed());
    assert!(sb.poll(&mut b) && b.view.fov_deg == 77.0);
    // Its own save wakes it too, and there is nothing to take in.
    b.view.fov_deg = 78.0;
    sb.save(&mut b).unwrap();
    rx.recv_timeout(Duration::from_secs(20)).unwrap();
    assert!(sb.changed() && !sb.poll(&mut b));
    drop(sb);
}

#[test]
fn tables_merge_by_key_and_recent_lists_keep_both_sides() {
    let dir = Dir::with("tables", |s| {
        s.keybindings.insert("undo".into(), "Ctrl+Alt+Z".into());
        s.add_recent(Path::new("C:/maps/old.vmf"));
        s.add_recent(Path::new("C:/maps/older.vmf"));
    });
    let path = dir.file();
    let (mut a, mut sa) = open(&path);
    let (mut b, mut sb) = open(&path);
    a.keybindings.insert("save_map".into(), "Ctrl+Shift+S".into());
    a.compile.compiler_by_game.insert("hl2".into(), "stock".into());
    a.add_recent(Path::new("C:/maps/a.vmf"));
    a.add_recent_material("A/WALL");
    sa.save(&mut a).unwrap();
    b.keybindings.insert("redo".into(), "Ctrl+Alt+Y".into());
    b.keybindings.remove("undo");
    b.compile.compiler_by_game.insert("ep2".into(), "vrad++".into());
    b.add_recent(Path::new("C:/maps/b.vmf"));
    b.recent_files.retain(|p| p != Path::new("C:/maps/older.vmf")); // B took one out
    b.add_recent_material("b/floor");
    sb.save(&mut b).unwrap();

    let d = on_disk(&path);
    assert_eq!(d.keybindings.get("save_map").map(String::as_str), Some("Ctrl+Shift+S"));
    assert_eq!(d.keybindings.get("redo").map(String::as_str), Some("Ctrl+Alt+Y"));
    assert!(!d.keybindings.contains_key("undo"), "B removed it");
    assert_eq!(d.compile.compiler_by_game.len(), 2);
    let recent: Vec<&str> = d.recent_files.iter().filter_map(|p| p.to_str()).collect();
    assert_eq!(recent, ["C:/maps/b.vmf", "C:/maps/a.vmf", "C:/maps/old.vmf"], "B's first, A's kept, the removed gone");
    assert_eq!(d.browser.recent_materials, ["b/floor", "a/wall"]);
    assert_eq!(b.recent_files, d.recent_files, "B shows the merged list");
    // A takes it in while running.
    assert!(sa.poll(&mut a));
    assert_eq!(a.recent_files, d.recent_files);
    assert!(a.keybindings.contains_key("redo") && !a.keybindings.contains_key("undo"));

    // Both add a map before either looks: the open window keeps both at once, its own first.
    a.add_recent(Path::new("C:/maps/a2.vmf"));
    b.add_recent(Path::new("C:/maps/b2.vmf"));
    sb.save(&mut b).unwrap();
    assert!(sa.poll(&mut a));
    let recent: Vec<&str> = a.recent_files.iter().filter_map(|p| p.to_str()).take(2).collect();
    assert_eq!(recent, ["C:/maps/a2.vmf", "C:/maps/b2.vmf"]);
    sa.save(&mut a).unwrap();
    assert_eq!(on_disk(&path).recent_files, a.recent_files);
    // Other lists are one value: the last writer wins.
    a.game.mount_app_ids = vec![220];
    b.game.mount_app_ids = vec![420];
    sa.save(&mut a).unwrap();
    sb.save(&mut b).unwrap();
    assert_eq!(on_disk(&path).game.mount_app_ids, [420]);
}
fn two_mods(s: &mut Settings) {
    let mut one = ModProfile::for_game_dir("One", Path::new("C:/games/one"));
    one.launch_args = "-one".into();
    let mut two = ModProfile::for_game_dir("Two", Path::new("C:/games/two"));
    two.launch_args = "-two".into();
    s.mod_profiles.add(one).unwrap();
    s.mod_profiles.add(two).unwrap();
    crate::mod_profiles::switch_settings(s, "one").unwrap();
}

#[test]
fn mod_profiles_merge_by_name() {
    let dir = Dir::with("profiles", two_mods);
    let path = dir.file();
    let (mut a, mut sa) = open(&path);
    let (mut b, mut sb) = open(&path);
    assert_eq!(a.mod_profiles.active, "one");
    a.mod_profiles.add(ModProfile::for_game_dir("Three", Path::new("C:/games/three"))).unwrap();
    sa.save(&mut a).unwrap();
    b.mod_profiles.add(ModProfile::for_game_dir("Four", Path::new("C:/games/four"))).unwrap();
    b.mod_profiles.find_mut("two").unwrap().launch_args = "-two -dev".into();
    sb.save(&mut b).unwrap();
    let d = on_disk(&path);
    let ids: Vec<&str> = d.mod_profiles.profiles.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["one", "two", "four", "three"], "both new profiles are there");
    assert_eq!(d.mod_profiles.find("two").unwrap().launch_args, "-two -dev");
    assert_eq!(d.mod_profiles.find("three").unwrap().game_dir, Path::new("C:/games/three"));
    // One window removes a profile the other changed a part of: removing wins, no half profile is written.
    let (mut a, mut sa) = open(&path);
    let (mut b, mut sb) = open(&path);
    crate::mod_profiles::remove_profile(&mut a, "four").unwrap();
    sa.save(&mut a).unwrap();
    b.mod_profiles.find_mut("four").unwrap().launch_args = "-x".into();
    sb.save(&mut b).unwrap();
    let d = on_disk(&path);
    assert!(d.mod_profiles.find("four").is_none() && d.mod_profiles.profiles.iter().all(|p| !p.id.is_empty()));
    assert_eq!(d.mod_profiles.profiles.len(), 3);
}

#[test]
fn windows_on_different_mods_keep_their_mods_apart() {
    let dir = Dir::with("mods", two_mods);
    let path = dir.file();
    let (mut a, mut sa) = open(&path);
    let (mut b, mut sb) = open(&path);
    assert_eq!(b.compile.game_args, "-one");

    // A switches to the other mod; B stays on the first and changes its launch options.
    crate::mod_profiles::switch_settings(&mut a, "two").unwrap();
    sa.save(&mut a).unwrap();
    assert!(!sb.poll(&mut b), "a mod switch elsewhere does not reach a running window");
    b.compile.game_args = "-one -dev".into();
    assert!(sb.save(&mut b).unwrap().written);

    let d = on_disk(&path);
    assert_eq!(d.mod_profiles.active, "two", "the last switch stays");
    assert_eq!(d.compile.game_args, "-two", "the live block in the file is the active mod's");
    assert_eq!(d.game.game, a.game.game);
    assert_eq!(d.mod_profiles.find("one").unwrap().launch_args, "-one -dev", "B's change went to B's own mod");
    assert_eq!((b.mod_profiles.active.as_str(), b.compile.game_args.as_str()), ("one", "-one -dev"));
    assert!(!sb.save(&mut b).unwrap().written, "and it is not written again and again");
    assert!(!sa.poll(&mut a) && a.compile.game_args == "-two");
    assert!(!sa.save(&mut a).unwrap().written);
    // On the same mod the block is shared key by key.
    let (mut c, mut sc) = open(&path);
    c.compile.game_args = "-two -console".into();
    sc.save(&mut c).unwrap();
    assert!(sa.poll(&mut a) && a.compile.game_args == "-two -console");
}

#[test]
fn keys_of_another_build_survive_a_save() {
    let dir = Dir::with("unknown", |_| {});
    let path = dir.file();
    let newer = text(&path).replace("[view]\n", "[view]\nfuture_view_key = \"x\"\n")
        + "\n[render]\nlit_future_light = 0.5\n\n[some_future_package]\nanswer = 42\nnames = [\"a\", \"b\"]\n";
    assert!(newer.contains("future_view_key"));
    std::fs::write(&path, newer).unwrap();
    let kept = |path: &Path| {
        let t: Table = text(path).parse().unwrap();
        t["view"]["future_view_key"].as_str() == Some("x")
            && t["render"]["lit_future_light"].as_float() == Some(0.5)
            && t["some_future_package"]["answer"].as_integer() == Some(42)
            && t["some_future_package"]["names"].as_array().is_some_and(|a| a.len() == 2)
    };
    let (mut b, mut sb) = open(&path);
    sb.save(&mut b).unwrap();
    assert!(kept(&path), "a window that changed nothing");
    b.edit.grid_size = 2.0;
    b.transitions.suggest_pairs = false;
    assert!(sb.save(&mut b).unwrap().written);
    assert!(kept(&path), "a window that changed something:\n{}", text(&path));
    let d = on_disk(&path);
    assert!(d.edit.grid_size == 2.0 && !d.transitions.suggest_pairs);
    assert_eq!(sb.save(&mut b).unwrap(), Saved::default(), "the same text is not written twice");
    // A key this build reads stays under this build's control.
    b.transitions.suggest_pairs = true;
    sb.save(&mut b).unwrap();
    assert!(kept(&path) && on_disk(&path).transitions.suggest_pairs);
    // The table with the unknown key gets its first known value from this build: the unknown key stays in it.
    b.render.light_preview_match_compile = false;
    sb.save(&mut b).unwrap();
    assert!(kept(&path) && !on_disk(&path).render.light_preview_match_compile, "{}", text(&path));
    b.render.light_preview_match_compile = true;
    sb.save(&mut b).unwrap();
    assert!(kept(&path) && on_disk(&path).render == b.render);
    assert_eq!(sb.save(&mut b).unwrap(), Saved::default());
}

#[test]
fn privacy_and_ai_permissions_are_not_taken_in_while_running() {
    for table in ["privacy", "mcp", "game", "mod_profiles"] {
        assert!(merge::touches(&[table.to_owned(), "x".to_owned()], HELD), "{table}");
    }
    let dir = Dir::with("privacy", |_| {});
    let path = dir.file();
    let (mut a, mut sa) = open(&path);
    let (mut b, mut sb) = open(&path);
    // The user changes the AI permissions in window A.
    a.privacy.ai_mode = AiMode::Auto;
    a.privacy.ai_extra_roots.push(PathBuf::from("C:/elsewhere"));
    a.view.fov_deg = 95.0;
    sa.save(&mut a).unwrap();
    assert!(sb.poll(&mut b) && b.view.fov_deg == 95.0, "the other settings arrive");
    assert_eq!(b.privacy, Settings::default().privacy, "window B keeps the permissions it started with");
    // B closes: it does not put its own permissions back over the user's choice either.
    assert!(!sb.save(&mut b).unwrap().written);
    assert_eq!(on_disk(&path).privacy.ai_mode, AiMode::Auto);
    // A hand edit (or any other program writing the file) is the same: it waits for the next start.
    let edited = text(&path).replace("ai_mode = \"auto\"", "ai_mode = \"ask\"");
    assert_ne!(edited, text(&path));
    std::fs::write(&path, edited).unwrap();
    assert!(!sb.poll(&mut b) && !sa.poll(&mut a));
    assert_eq!((a.privacy.ai_mode, b.privacy.ai_mode), (AiMode::Auto, AiMode::Levels));
    // What the user changes in B is saved beside it, key by key.
    b.privacy.offline_only = true;
    sb.save(&mut b).unwrap();
    let d = on_disk(&path);
    assert!(d.privacy.offline_only && d.privacy.ai_mode == AiMode::Ask, "the next start reads the file as always");
    assert_eq!(d.privacy.ai_extra_roots, [PathBuf::from("C:/elsewhere")]);
    assert_eq!(b.privacy.ai_mode, AiMode::Levels);
}
#[test]
fn saving_at_the_same_time_never_breaks_the_file_or_loses_a_change() {
    const WINDOWS: usize = 6;
    const SAVES: usize = 20;
    let dir = Dir::with("stress", |_| {});
    let path = dir.file();
    let done = std::sync::atomic::AtomicBool::new(false);
    let broken = std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut broken = 0;
            while !done.load(Ordering::Relaxed) {
                if let Ok(t) = std::fs::read_to_string(&path)
                    && toml::from_str::<Settings>(&t).is_err()
                {
                    broken += 1;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            broken
        });
        let windows: Vec<_> = (0..WINDOWS)
            .map(|w| {
                let path = &path;
                scope.spawn(move || {
                    let (mut s, mut sync) = open(path);
                    for n in 0..SAVES {
                        s.keybindings.insert(format!("w{w}_{n}"), "Ctrl+K".into());
                        if n % 5 == 0 {
                            sync.poll(&mut s);
                        }
                        sync.save(&mut s).unwrap();
                    }
                })
            })
            .collect();
        for w in windows {
            w.join().unwrap();
        }
        done.store(true, Ordering::Relaxed);
        reader.join().unwrap()
    });
    assert_eq!(broken, 0, "a reader never sees half a file");
    let d = on_disk(&path);
    for w in 0..WINDOWS {
        for n in 0..SAVES {
            assert!(d.keybindings.contains_key(&format!("w{w}_{n}")), "w{w}_{n} was lost");
        }
    }
    assert_eq!(toml::from_str::<Settings>(&text(&path)).unwrap().keybindings.len(), WINDOWS * SAVES);
    assert!(!dir.0.read_dir().unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".tmp")));
}

#[test]
fn a_file_that_cannot_be_read_is_replaced_and_a_copy_stays() {
    let dir = Dir::new("invalid");
    let path = dir.file();
    std::fs::write(&path, "[view\nfov_deg = ").unwrap();
    let (mut s, mut sync) = open(&path);
    s.view.fov_deg = 99.0;
    assert!(sync.save(&mut s).unwrap().written);
    assert_eq!(on_disk(&path).view.fov_deg, 99.0);
    assert_eq!(text(&path.with_extension("toml.invalid.bak")), "[view\nfov_deg = ");
    // No file at all: the first save writes all of it.
    let fresh = dir.0.join("new").join("settings.toml");
    let (mut s, mut sync) = open(&fresh);
    assert!(sync.save(&mut s).unwrap().written && text(&fresh).contains("[view]"));
    assert!(!sync.save(&mut s).unwrap().written);
}

#[test]
fn an_old_file_is_converted_once() {
    let dir = Dir::new("old");
    let path = dir.file();
    std::fs::write(&path, "revision = 0\nlanguage = \"Fr\"\nlanguage_chosen = true\n\n[selection]\nbox_confirm = true\n")
        .unwrap();
    let (mut a, mut sa) = open(&path);
    let (mut b, mut sb) = open(&path);
    assert!(!a.selection.box_confirm);
    assert!(sa.save(&mut a).unwrap().written, "the converted settings are written by the first window that saves");
    assert!(text(&path).contains(&format!("revision = {}", crate::settings::SETTINGS_REVISION)));
    assert!(dir.0.read_dir().unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains(".pre-modprofiles-")));
    assert!(!sb.save(&mut b).unwrap().written && !sa.save(&mut a).unwrap().written);
    b.selection.box_confirm = true;
    sb.save(&mut b).unwrap();
    assert!(on_disk(&path).selection.box_confirm, "a choice made after the conversion stays");
}

#[test]
fn a_run_that_never_saves_says_so() {
    let mut out = serde_json::json!({ "path": "view.fov_deg", "value": 90.0, "saved": true });
    SyncRuntime::default().report_saved(&mut out);
    assert!(out["saved"] == true && out.get("not_saved").is_none());
    for (why, word) in [(NoSave::Automated, "--script"), (NoSave::NoSaveSettings, "--no-save-settings")] {
        let rt = SyncRuntime { sync: None, no_save: Some(why), ..SyncRuntime::default() };
        rt.report_saved(&mut out);
        assert!(out["saved"] == false && out["not_saved"].as_str().unwrap().contains(word), "{out}");
    }
}

#[test]
fn every_key_is_compared_and_the_tables_read_back() {
    let mut s = Settings { language_chosen: true, ..Settings::default() };
    two_mods(&mut s);
    s.migrate();
    s.keybindings.insert("undo".into(), "Ctrl+Alt+Z".into());
    s.add_recent(Path::new("C:/maps/a.vmf"));
    s.view.fov_deg = 101.5;
    let full = full_table(&s);
    assert_eq!(full.len(), 50, "every field of Settings");
    for key in ["revision", "recent_files", "privacy", "mcp", "selection", "transitions", "mods", "mod_profiles"] {
        assert!(full.contains_key(key), "{key}");
    }
    assert!(full["mod_profiles"]["profiles"]["two"]["launch_args"].as_str() == Some("-two"), "by name");
    let back = |s: &Settings| {
        let mut back = from_full(full_table(s)).unwrap();
        assert_eq!(full_table(&back), full_table(s));
        keep_unsaved(&mut back, s); // the mod's compile target is worked out, never saved
        back
    };
    assert_eq!(back(&s), s);
    let text = toml::to_string_pretty(&s).unwrap();
    assert_eq!(full_table(&toml::from_str::<Settings>(&text).unwrap()), full, "the same through the file");
    // A list with a repeated name stays a list.
    let mut twice = s.clone();
    twice.mod_profiles.profiles[1].id = "one".into();
    assert!(full_table(&twice)["mod_profiles"]["profiles"].is_array());
    assert_eq!(back(&twice), twice);
}

#[test]
fn every_unsaved_field_is_kept() {
    // `keep_unsaved` names the #[serde(skip)] fields of the settings. A new one changes this count: add it there.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![
        src.join("automation.rs"),
        src.join("layout.rs"),
        src.join("budget.rs"),
        src.join("fgd_scan.rs"), // 2, both in DetectedFgd (not a setting)
        src.join("../../hp-sniffer/src/settings.rs"),
    ];
    for dir in ["settings", "mod_profiles"] {
        files.extend(src.join(dir).read_dir().unwrap().flatten().map(|e| e.path()));
    }
    let skips: usize = files
        .iter()
        .map(|f| std::fs::read_to_string(f).unwrap_or_else(|e| panic!("{}: {e}", f.display())))
        .map(|t| t.matches("#[serde(skip)]").count())
        .sum();
    assert_eq!(skips, 8, "a #[serde(skip)] field was added or removed: see settings_sync::keep_unsaved");

    let dir = Dir::with("unsaved", |_| {});
    let path = dir.file();
    let (mut b, mut sb) = open(&path);
    b.game.game_dirs.insert("ep2".into(), PathBuf::from("C:/games/ep2"));
    b.set_map_game(Some("ep2"));
    b.mod_profiles.backup_pending = true;
    let (target, target_dir) = (b.compile.target.clone(), b.compile.target_dir.clone());
    assert!(target.is_some() && target_dir.is_some());
    let (mut a, mut sa) = open(&path);
    a.view.fov_deg = 70.0;
    sa.save(&mut a).unwrap();
    assert!(sb.poll(&mut b) && b.view.fov_deg == 70.0);
    assert_eq!(b.game.map_game.as_deref(), Some("ep2"));
    assert_eq!((b.compile.target.clone(), b.compile.target_dir.clone()), (target, target_dir));
    assert!(b.mod_profiles.backup_pending);
}
#[test]
fn a_key_each_window_works_out_for_itself_is_not_handed_back_and_forth_for_ever() {
    // Stand-in for where a tool window stands: each window writes its own value again whenever it sees another.
    let dir = Dir::with("bounce", |_| {});
    let path = dir.file();
    let (mut a, mut sa) = open(&path);
    let (mut b, mut sb) = open(&path);
    let mut writes = 0;
    for round in 0..8u8 {
        sa.poll(&mut a);
        a.view.fov_deg = 100.0;
        a.edit.grid_size = 4.0 + f64::from(round); // an ordinary change beside it
        writes += usize::from(sa.save(&mut a).unwrap().written);
        sb.poll(&mut b);
        assert_eq!(b.edit.grid_size, 4.0 + f64::from(round), "ordinary keys still arrive");
        b.view.fov_deg = 110.0;
        let before = text(&path);
        sb.save(&mut b).unwrap();
        writes += usize::from(text(&path) != before);
    }
    assert!((a.view.fov_deg, b.view.fov_deg) == (100.0, 110.0));
    assert!(writes <= 8 + 4, "{writes} writes: the key kept going back and forth");
    // A key that was simply changed twice elsewhere keeps arriving.
    let (mut c, mut sc) = open(&path);
    c.view.camera_speed = 500.0;
    sc.save(&mut c).unwrap();
    assert!(sa.poll(&mut a) && a.view.camera_speed == 500.0);
    c.view.camera_speed = 600.0;
    sc.save(&mut c).unwrap();
    assert!(sa.poll(&mut a) && a.view.camera_speed == 600.0);
}

#[cfg(windows)]
#[test]
fn a_file_that_is_locked_for_a_moment_is_read_at_the_next_try() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = Dir::with("locked", |_| {});
    let path = dir.file();
    let (mut b, mut sb) = open(&path);
    let (mut a, mut sa) = open(&path);
    a.view.fov_deg = 101.5;
    sa.save(&mut a).unwrap();
    let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
    assert!(!sb.poll(&mut b), "nothing can be read while it is locked");
    drop(lock);
    assert!(sb.poll(&mut b), "the change is not lost");
    assert_eq!(b.view.fov_deg, 101.5);
}

#[test]
fn a_change_with_the_same_time_and_length_is_still_seen() {
    let dir = Dir::with("tick", |s| s.view.fov_deg = 75.0);
    let path = dir.file();
    let before = std::fs::metadata(&path).unwrap();
    let (mut b, mut sb) = open(&path);
    let changed = text(&path).replace("fov_deg = 75.0", "fov_deg = 70.0");
    let other = if changed == text(&path) {
        let (mut a, mut sa) = open(&path);
        a.view.fov_deg = 70.0;
        sa.save(&mut a).unwrap();
        text(&path)
    } else {
        changed
    };
    std::fs::write(&path, &other).unwrap();
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(before.modified().unwrap()).unwrap();
    let after = std::fs::metadata(&path).unwrap();
    assert_eq!((after.modified().unwrap(), after.len()), (before.modified().unwrap(), before.len()), "the case under test");
    assert!(sb.poll(&mut b) && b.view.fov_deg == 70.0);
}
