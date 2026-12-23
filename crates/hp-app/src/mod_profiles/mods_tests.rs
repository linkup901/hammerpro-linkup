//! Tests of mods.rs (test copies, ignore patterns, the settings), the map prompt and the new maps indicator.

use std::path::{Path, PathBuf};

use super::mods::{self, Classifier, HiddenReason, ModsSettings, ProfileSig};
use super::new_maps::{self, SeenStore};
use super::*;
use crate::settings::Settings;

struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A folder outside the default ignore patterns' reach is not needed: the tests give their own patterns.
fn tmp(tag: &str) -> Tmp {
    let dir = std::env::temp_dir().join(format!("hp_mods_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Tmp(dir)
}

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn gameinfo(game: &str, app: u32, paths: &[&str]) -> String {
    let lines: String = paths.iter().map(|p| format!("            Game \"{p}\"\n")).collect();
    format!("\"GameInfo\"\n{{\n    game \"{game}\"\n    FileSystem\n    {{\n        SteamAppId {app}\n        SearchPaths\n        {{\n{lines}        }}\n    }}\n}}\n")
}

fn pats(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn settings_default_and_old_files() {
    let d = ModsSettings::default();
    assert!(!d.auto_find_at_startup, "nothing is looked for at start-up by default");
    assert!(d.ask_on_map_open && d.hide_test_copies && d.new_maps && !d.new_maps_toast);
    assert!(d.ignore_paths.iter().any(|p| p == r"*\testgame\*") && d.ignore_paths.iter().any(|p| p == r"*-staging\*"));
    assert!(d.new_maps_ignore.iter().any(|p| p == "*_review*") && d.new_maps_ignore.iter().any(|p| p == r"compile-*\"));
    // A settings file written before this version has no [mods]: everything takes its default (off).
    let old: Settings = toml::from_str("revision = 4\n[mod_profiles]\nactive = \"x\"\nmigrated = true\n").unwrap();
    assert_eq!(old.mods, d);
    // A file with only some keys keeps the defaults of the others.
    let some: Settings = toml::from_str("[mods]\nnew_maps_toast = true\n").unwrap();
    assert!(some.mods.new_maps_toast && !some.mods.auto_find_at_startup && !some.mods.ignore_paths.is_empty());
    // The default table is not written; a changed one comes back the same.
    let text = toml::to_string(&Settings::default()).unwrap();
    assert!(!text.contains("[mods]"), "{text}");
    let mut s = Settings::default();
    s.mods.auto_find_at_startup = true;
    s.mods.ignore_paths = pats(&[r"D:\scratch\*"]);
    let back: Settings = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
    assert_eq!(back.mods, s.mods);
    // The start-up scan needs the new switch even with the Checks and automation task on.
    let mut state = crate::testing::test_state();
    assert!(!discover::enabled(&state));
    discover::request_startup(&mut state);
    assert!(!state.runtime.mod_profiles.rescan, "no scan at start-up by default");
    state.settings.mods.auto_find_at_startup = true;
    assert!(discover::enabled(&state));
}

#[test]
fn globs_and_ignored_folders() {
    assert!(mods::glob_match("*_review*", "bs2_town_REVIEW2.vmf"));
    assert!(mods::glob_match(r"a\?c", "A/bc") && !mods::glob_match("a?c", "ac"));
    assert!(mods::glob_match("*", "") && !mods::glob_match("x*", "ax"));
    let d = mods::default_ignore_paths();
    for dir in [
        r"E:\SourceDev\BS2-workshop-staging\testgame",
        r"E:\Work\testgame",
        r"E:\Work\my-staging\game",
        r"E:\Work\review-3\game",
        r"E:\Work\compile-0412\game",
        r"C:\Users\me\AppData\Local\Temp\x\game",
    ] {
        assert!(mods::ignored_by(&d, Path::new(dir)).is_some(), "{dir}");
    }
    for dir in [r"C:\Steam\steamapps\sourcemods\mymod", r"E:\Work\testgames", r"E:\staging\mod", r"E:\preview\mod"] {
        assert!(mods::ignored_by(&d, Path::new(dir)).is_none(), "{dir}");
    }
    // A plain folder is a pattern too: the folder and everything in it.
    let own = pats(&[r"E:\Scratch", " "]);
    assert!(mods::ignored_by(&own, Path::new(r"e:/scratch/a/b")).is_some());
    assert!(mods::ignored_by(&own, Path::new(r"E:\Scratch")).is_some());
    assert!(mods::ignored_by(&own, Path::new(r"E:\Scratch2")).is_none());
}

#[test]
fn test_copies_are_told_from_real_mods() {
    let t = tmp("classify");
    let real = t.0.join("mods").join("MyMod");
    let text = gameinfo("My Mod", 243730, &["|gameinfo_path|.", "hl2"]);
    write(&real.join("gameinfo.txt"), &text);
    let c = Classifier { sigs: vec![ProfileSig::from_text("my-mod", &real, &text)], patterns: Vec::new(), copies: true };

    // The same gameinfo.txt somewhere else (CRLF or not): an identical copy.
    let same = t.0.join("work").join("copy");
    let h = c.classify(&same, &text.replace('\n', "\r\n")).unwrap();
    assert_eq!((h.reason, h.of.as_str()), (HiddenReason::IdenticalGameinfo, "my-mod"));

    // Same game and AppID with search paths into the profile's folder: a derived copy.
    let derived = gameinfo("My Mod", 243730, &[&real.display().to_string(), "hl2"]);
    let h = c.classify(&t.0.join("work").join("derived"), &derived).unwrap();
    assert_eq!((h.reason, h.of.as_str()), (HiddenReason::DerivedCopy, "my-mod"));
    let sub = gameinfo("My Mod", 243730, &[&format!("{}/custom/x", real.display()).replace('\\', "/"), "hl2"]);
    assert_eq!(c.classify(&t.0.join("work").join("sub"), &sub).unwrap().reason, HiddenReason::DerivedCopy);

    // A real new mod: another name, or the same name with its own folders, or another AppID.
    let other = gameinfo("Other Mod", 243730, &[&real.display().to_string()]);
    assert_eq!(c.classify(&t.0.join("work").join("other"), &other), None);
    let own = gameinfo("My Mod", 243730, &["|gameinfo_path|.", "hl2", "episodic"]);
    assert_eq!(c.classify(&t.0.join("work").join("own"), &own), None);
    let app = gameinfo("My Mod", 420, &[&real.display().to_string()]);
    assert_eq!(c.classify(&t.0.join("work").join("app"), &app), None);
    // A folder next to the profile whose name starts the same is not inside it.
    let near = gameinfo("My Mod", 243730, &[&format!("{}2", real.display())]);
    assert_eq!(c.classify(&t.0.join("work").join("near"), &near), None);
    // The profile's own folder is never its copy.
    assert_eq!(c.classify(&real, &text), None);

    // An ignore pattern wins and names itself; with copies off only patterns hide.
    let p = Classifier { patterns: pats(&[r"*\work\*"]), ..c.clone() };
    let h = p.classify(&t.0.join("work").join("other"), &other).unwrap();
    assert_eq!((h.reason, h.of.as_str()), (HiddenReason::IgnoredPath, r"*\work\*"));
    let off = Classifier { copies: false, ..c.clone() };
    assert_eq!(off.classify(&same, &text), None);

    // The scan lists real mods and hides the copies.
    let lib = t.0.join("Lib");
    let sm = lib.join("steamapps").join("sourcemods");
    write(&sm.join("Copy").join("gameinfo.txt"), &derived);
    write(&sm.join("New").join("gameinfo.txt"), &other);
    write(&sm.join("Same").join("gameinfo.txt"), &text);
    let input = discover::ScanInput { libraries: vec![lib], known: vec![real.clone()], classifier: c.clone(), ..Default::default() };
    let r = discover::scan(&input);
    assert_eq!(r.found.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Other Mod"], "{r:?}");
    let hidden: Vec<(&str, HiddenReason)> = r.hidden.iter().map(|h| (h.game_dir.file_name().unwrap().to_str().unwrap(), h.reason)).collect();
    assert_eq!(hidden, [("Copy", HiddenReason::DerivedCopy), ("Same", HiddenReason::IdenticalGameinfo)]);

    // A file in a copy (an FGD of a test game folder) is hidden; one in a real mod is not.
    assert_eq!(c.file_hidden(&sm.join("Copy").join("fgd").join("a.fgd")).unwrap().reason, HiddenReason::DerivedCopy);
    assert_eq!(c.file_hidden(&sm.join("New").join("a.fgd")), None);
    assert_eq!(c.file_hidden(&real.join("a.fgd")), None);
    assert_eq!(p.file_hidden(&t.0.join("work").join("loose.fgd")).unwrap().reason, HiddenReason::IgnoredPath);
}

#[test]
fn map_prompt_asks_once_and_never_again() {
    let t = tmp("mapask");
    let real = t.0.join("mods").join("MyMod");
    let text = gameinfo("My Mod", 243730, &["|gameinfo_path|."]);
    write(&real.join("gameinfo.txt"), &text);
    let newmod = t.0.join("mods").join("NewMod");
    write(&newmod.join("gameinfo.txt"), &gameinfo("New Mod", 243730, &["|gameinfo_path|."]));
    let copy = t.0.join("stage").join("game");
    write(&copy.join("gameinfo.txt"), &text);
    let map = newmod.join("mapsrc").join("a").join("one.vmf");
    write(&map, "");
    write(&copy.join("mapsrc").join("c.vmf"), "");
    write(&t.0.join("loose").join("l.vmf"), "");

    let mut s = Settings::default();
    s.mods.ignore_paths.clear();
    s.mod_profiles.add(ModProfile::for_game_dir("My Mod", &real)).unwrap();
    // A map in a mod without a profile is asked about; the pure rule first.
    let f = discover::map_offer(&s, &[], &map).unwrap();
    assert_eq!((f.name.as_str(), f.game_dir.as_path(), f.found_in), ("New Mod", newmod.as_path(), "map"));
    assert_eq!(discover::map_offer(&s, &[newmod.clone()], &map), None, "asked this session");
    assert_eq!(discover::map_offer(&s, &[], &real.join("mapsrc").join("x.vmf")), None, "has a profile");
    assert_eq!(discover::map_offer(&s, &[], &copy.join("mapsrc").join("c.vmf")), None, "a test copy is never offered");
    assert_eq!(discover::map_offer(&s, &[], &t.0.join("loose").join("l.vmf")), None, "no game folder above");
    s.mods.hide_test_copies = false;
    assert!(discover::map_offer(&s, &[], &copy.join("mapsrc").join("c.vmf")).is_some());
    s.mods.ignore_paths = pats(&[r"*\stage\*"]);
    assert_eq!(discover::map_offer(&s, &[], &copy.join("mapsrc").join("c.vmf")), None, "an ignored folder");
    s.mods.ask_on_map_open = false;
    assert_eq!(discover::map_offer(&s, &[], &map), None, "switched off");
    s.mods.ask_on_map_open = true;

    // In the editor: asked once per session.
    let mut state = crate::testing::test_state();
    state.settings = s.clone();
    discover::offer_for_map(&mut state, &map);
    assert_eq!(state.runtime.mod_profiles.map_offer.as_ref().unwrap().game_dir, newmod);
    assert!(state.runtime.mod_profiles.offer.is_empty(), "not the start-up prompt");
    assert_eq!(discover::not_now(&mut state, Some(&newmod)), 1);
    assert!(state.runtime.mod_profiles.map_offer.is_none());
    discover::offer_for_map(&mut state, &map);
    assert!(state.runtime.mod_profiles.map_offer.is_none(), "Not now: not asked again this session");
    assert!(state.settings.mod_profiles.ignored.is_empty());

    // Never for this folder is saved in the settings: not asked in a later session either.
    let mut state = crate::testing::test_state();
    state.settings = s.clone();
    discover::offer_for_map(&mut state, &map);
    discover::ignore(&mut state, &newmod).unwrap();
    assert!(state.runtime.mod_profiles.map_offer.is_none() && state.settings_dirty);
    assert_eq!(state.settings.mod_profiles.ignored, [newmod.clone()]);
    let saved: Settings = toml::from_str(&toml::to_string(&state.settings).unwrap()).unwrap();
    assert_eq!(discover::map_offer(&saved, &[], &map), None);

    // Set up opens the confirmation of that folder.
    let mut state = crate::testing::test_state();
    state.settings = s;
    discover::offer_for_map(&mut state, &map);
    discover::set_up(&mut state, &newmod).unwrap();
    assert!(state.runtime.mod_profiles.map_offer.is_none());
    assert_eq!(state.runtime.mod_profiles.confirm.as_ref().unwrap().profile.game_dir, newmod);
}

#[test]
fn a_scan_the_user_asked_for_lists_without_prompting() {
    let t = tmp("manual");
    let lib = t.0.join("Lib");
    let dir = lib.join("steamapps").join("sourcemods").join("ModA");
    write(&dir.join("gameinfo.txt"), &gameinfo("Mod A", 243730, &["|gameinfo_path|."]));
    let input = discover::ScanInput { libraries: vec![lib], ..Default::default() };
    let mut state = crate::testing::test_state();
    discover::find_now(&mut state);
    let work = input.clone();
    discover::start_with(&mut state, move || discover::scan(&work));
    assert!(discover::wait(&mut state, std::time::Duration::from_secs(30)));
    assert!(state.runtime.mod_profiles.offer.is_empty(), "no New mod found prompt");
    let (found, hidden) = discover::listed(&state);
    assert_eq!((found.len(), hidden.len()), (1, 0));
    // The mod listed can be set up, or never offered again.
    discover::set_up(&mut state, &dir).unwrap();
    assert!(state.runtime.mod_profiles.confirm.is_some());
    discover::ignore(&mut state, &dir).unwrap();
    assert!(discover::listed(&state).0.is_empty());
    // The start-up scan (when it is switched on) still prompts.
    let mut state = crate::testing::test_state();
    discover::start_with(&mut state, move || discover::scan(&input));
    assert!(discover::wait(&mut state, std::time::Duration::from_secs(30)));
    assert_eq!(state.runtime.mod_profiles.offer.len(), 1);
}

#[test]
fn fgds_of_test_copies_are_not_offered() {
    use crate::fgd_scan;
    let t = tmp("fgdcopies");
    let real = t.0.join("mods").join("MyMod");
    let text = gameinfo("My Mod", 243730, &["|gameinfo_path|."]);
    write(&real.join("gameinfo.txt"), &text);
    write(&real.join("mymod.fgd"), "@PointClass = my_ent : \"E\" []\n");
    let copy = t.0.join("stage").join("testgame");
    write(&copy.join("gameinfo.txt"), &text);
    write(&copy.join("copy.fgd"), "@PointClass = copy_ent : \"C\" []\n");
    let other = t.0.join("mods").join("Other");
    write(&other.join("gameinfo.txt"), &gameinfo("Other", 243730, &["|gameinfo_path|."]));
    write(&other.join("other.fgd"), "@PointClass = other_ent : \"O\" []\n");
    let mut input = fgd_scan::ScanInput {
        game: "mod:MyMod".to_owned(),
        game_dir: Some(real.clone()),
        extra_game_dirs: vec![copy.clone(), other.clone()],
        ..Default::default()
    };
    let names = |r: &fgd_scan::ScanResult| {
        let mut v: Vec<String> = r.offered.iter().map(|d| d.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    };
    // Without the classifier (the old behaviour) the copy's FGD is offered too.
    assert_eq!(names(&fgd_scan::scan(&input)), ["copy.fgd", "mymod.fgd", "other.fgd"]);
    input.copies = Classifier { sigs: vec![ProfileSig::from_text("my-mod", &real, &text)], patterns: Vec::new(), copies: true };
    let r = fgd_scan::scan(&input);
    assert_eq!(names(&r), ["mymod.fgd", "other.fgd"], "the mod's own FGD and a real mod's FGD are still offered");
    assert_eq!(r.in_test_copies, [copy.join("copy.fgd")]);
    // An ignored folder hides its FGDs as well.
    input.copies = Classifier { sigs: Vec::new(), patterns: pats(&[r"*\Other\*"]), copies: false };
    assert_eq!(names(&fgd_scan::scan(&input)), ["copy.fgd", "mymod.fgd"]);
}

#[test]
fn new_map_patterns() {
    let d = mods::default_new_maps_ignore();
    for rel in [
        "bs2_town_review.vmf",
        "bs2_town_ws_review2.vmf",
        r"compile-0412\bs2_town.vmf",
        r"sub\compile-x\deep\a.vmf",
        "autosave_3.vmf",
        r"autosave\a.vmf",
        "a.before-fix.vmf",
        "a.bak.vmf",
        "a_backup.vmf",
        r"town_review\a.vmf",
        "A_BACKUP_2.VMF",
    ] {
        assert!(new_maps::map_ignored(&d, Path::new(rel)), "{rel}");
    }
    for rel in ["bs2_town.vmf", r"chapter1\bs2_town.vmf", "compile-notes.vmf", "preview.vmf", r"compiled\a.vmf"] {
        assert!(!new_maps::map_ignored(&d, Path::new(rel)), "{rel}");
    }
    assert!(!new_maps::map_ignored(&[], Path::new("a_review.vmf")));
    assert!(new_maps::map_ignored(&pats(&["wip_*"]), Path::new("wip_a.vmf")));
}

#[test]
fn new_maps_first_run_seeds_then_counts() {
    let t = tmp("newmaps");
    let game = t.0.join("MyMod");
    let src = game.join("mapsrc");
    let extra = t.0.join("extra maps");
    write(&game.join("gameinfo.txt"), &gameinfo("My Mod", 243730, &["|gameinfo_path|."]));
    for f in ["a.vmf", "b.vmf", "a_review.vmf", r"compile-1\a.vmf", "notes.txt", "a.vmx"] {
        write(&src.join(f), "");
    }
    write(&extra.join("old.vmf"), "");
    let mut s = Settings::default();
    let mut p = ModProfile::for_game_dir("My Mod", &game);
    p.map_dirs = vec![extra.clone()];
    let id = s.mod_profiles.add(p).unwrap();
    let base = t.0.join("appdata");
    let w = new_maps::watches(&s, &base);
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].roots, [extra.clone(), src.clone()]);
    assert_eq!(w[0].store, base.join(&id).join(new_maps::STORE_FILE), "kept in the app data folder, not in the mod");
    assert_eq!(w[0].patterns, mods::default_new_maps_ignore());
    assert_eq!(new_maps::list_vmfs(&src, &w[0].patterns), [src.join("a.vmf"), src.join("b.vmf")]);

    // First run: everything that exists counts as seen.
    assert!(new_maps::check(&w[0]).is_empty(), "no flood after the update");
    let store = SeenStore::load(&w[0].store);
    assert_eq!((store.version, store.roots.len(), store.seen.len()), (1, 2, 3));
    assert!(!src.join(new_maps::STORE_FILE).exists() && !game.join(new_maps::STORE_FILE).exists());
    assert!(new_maps::check(&w[0]).is_empty());

    // New VMFs are counted; review copies, compile folders and backups are not.
    write(&src.join("c.vmf"), "");
    write(&src.join("sub").join("d.vmf"), "");
    write(&src.join("c_ws_review.vmf"), "");
    write(&src.join("autosave").join("c.vmf"), "");
    write(&src.join("c.vmf.bak"), "");
    assert_eq!(new_maps::check(&w[0]), [src.join("c.vmf"), src.join("sub").join("d.vmf")]);
    // Marking one, then all.
    assert_eq!(new_maps::mark_seen(&w[0], Some(&[src.join("c.vmf")])), 1);
    assert_eq!(new_maps::check(&w[0]), [src.join("sub").join("d.vmf")]);
    assert_eq!(new_maps::mark_seen(&w[0], None), 1);
    assert!(new_maps::check(&w[0]).is_empty());
    assert_eq!(new_maps::mark_seen(&w[0], None), 0);

    // A map folder added later is seeded too; a recent map is never new.
    let later = t.0.join("later");
    write(&later.join("x.vmf"), "");
    s.mod_profiles.profiles[0].map_dirs.push(later.clone());
    write(&src.join("e.vmf"), "");
    write(&src.join("f.vmf"), "");
    s.mod_profiles.profiles[0].recent_maps = vec![src.join("f.vmf")];
    let w = new_maps::watches(&s, &base);
    assert_eq!(new_maps::check(&w[0]), [src.join("e.vmf")]);
    write(&later.join("y.vmf"), "");
    assert_eq!(new_maps::check(&w[0]), [later.join("y.vmf"), src.join("e.vmf")]);

    // A profile's own patterns replace the default ones; switched off, nothing is watched.
    s.mod_profiles.profiles[0].new_maps_ignore = Some(pats(&["e.*", "y.*"]));
    let w = new_maps::watches(&s, &base);
    let now_new = [src.join("a_review.vmf"), src.join("autosave").join("c.vmf"), src.join("c_ws_review.vmf"), src.join("compile-1").join("a.vmf")];
    assert_eq!(new_maps::check(&w[0]), now_new, "not ignored any more");
    s.mods.new_maps = false;
    assert!(new_maps::watches(&s, &base).is_empty());
}

#[test]
fn new_maps_in_the_editor() {
    let t = tmp("newmaps_rt");
    let game = t.0.join("MyMod");
    let src = game.join("mapsrc");
    write(&game.join("gameinfo.txt"), &gameinfo("My Mod", 243730, &["|gameinfo_path|."]));
    write(&src.join("a.vmf"), "");
    let mut state = crate::testing::test_state();
    state.runtime.mod_profiles.new_maps.base = Some(t.0.join("appdata"));
    let id = state.settings.mod_profiles.add(ModProfile::for_game_dir("My Mod", &game)).unwrap();
    assert!(new_maps::list_now(&mut state).is_empty());
    write(&src.join("b.vmf"), "");
    write(&src.join("c.vmf"), "");
    let new = new_maps::list_now(&mut state);
    assert_eq!((new.len(), new[0].id.as_str(), new[0].maps.len()), (1, id.as_str(), 2));
    assert_eq!(state.runtime.mod_profiles.new_maps.total(), 2);

    // Opening a new map takes it off the count at once.
    new_maps::on_map_opened(&mut state, &src.join("b.vmf"));
    assert_eq!(state.runtime.mod_profiles.new_maps.total(), 1);
    assert!(new_maps::mark_now(&mut state, &id, Some(&[t.0.join("elsewhere.vmf")])).is_err());
    assert_eq!(new_maps::mark_now(&mut state, &id, None).unwrap(), 2);
    assert_eq!(state.runtime.mod_profiles.new_maps.total(), 0);
    assert!(new_maps::mark_now(&mut state, "nope", None).is_err());

    // The background thread reports the same through tick (never on the UI thread's files).
    write(&src.join("d.vmf"), "");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while state.runtime.mod_profiles.new_maps.total() == 0 && std::time::Instant::now() < until {
        new_maps::tick(&mut state);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(state.runtime.mod_profiles.new_maps.watching());
    assert_eq!(state.runtime.mod_profiles.new_maps.of(&id).unwrap().maps, [src.join("d.vmf")]);
    // Switched off: the thread stops and the badge goes.
    state.settings.mods.new_maps = false;
    new_maps::tick(&mut state);
    assert!(!state.runtime.mod_profiles.new_maps.watching());
    assert_eq!(state.runtime.mod_profiles.new_maps.total(), 0);
}
