use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hp_fgdscan_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch");
    dir
}

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
    std::fs::write(p, text).expect("write");
}

const BASE: &str = "@BaseClass = Targetname [ targetname(target_source) : \"Name\" ]\n@PointClass base(Targetname) = info_target : \"Target\" []\n";

/// A game with bin/base.fgd in use and a mod folder.
fn game(name: &str) -> (PathBuf, ScanInput) {
    let root = scratch(name);
    write(&root.join("bin").join("base.fgd"), BASE);
    let gd = root.join("mymod");
    write(&gd.join("gameinfo.txt"), "GameInfo { game \"My mod\" FileSystem { SteamAppId 243730 SearchPaths { game |gameinfo_path|. game |all_source_engine_paths|shared game |all_source_engine_paths|hl2/hl2_misc.vpk } } }");
    let input = ScanInput {
        game: "mod:mymod".into(),
        root: Some(root.clone()),
        game_dir: Some(gd.clone()),
        active: vec![root.join("bin").join("base.fgd")],
        include_dirs: vec![root.join("bin"), gd],
        ..ScanInput::default()
    };
    (root, input)
}

fn offered<'a>(r: &'a ScanResult, name: &str) -> Option<&'a DetectedFgd> {
    r.offered.iter().find(|d| d.file_name().eq_ignore_ascii_case(name))
}

#[test]
fn a_new_fgd_in_a_mod_is_detected_with_its_classes() {
    let (root, input) = game("new");
    let gd = input.game_dir.clone().unwrap();
    write(
        &gd.join("mymod.fgd"),
        "@include \"base.fgd\"\n@PointClass base(Targetname) = my_ent : \"Mine\" []\n@SolidClass base(Targetname) = func_mine : \"Mine\" []\n@PointClass base(Targetname) = info_target : \"Override\" []\n",
    );
    let r = scan(&input);
    let d = offered(&r, "mymod.fgd").expect("the mod FGD is offered");
    assert_eq!(d.status, FgdStatus::New);
    assert_eq!(d.sources, vec![FgdSource::Mod]);
    assert_eq!((d.classes_added, d.classes_overridden), (2, 1), "{d:?}");
    assert_eq!((d.point_classes, d.brush_classes), (2, 1));
    assert_eq!(d.includes, vec!["base.fgd".to_owned()]);
    assert!(!d.has_missing(), "{d:?}");
    assert!(offered(&r, "base.fgd").is_none(), "the FGD in use is not offered");
    assert_eq!(r.baseline.len(), 1, "the FGD in use is recorded without asking");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_changed_fgd_is_offered_again_and_one_in_use_as_updated() {
    let (root, mut input) = game("changed");
    let gd = input.game_dir.clone().unwrap();
    let f = gd.join("mymod.fgd");
    write(&f, "@PointClass = my_ent : \"Mine\" []\n");
    let r = scan(&input);
    let d = offered(&r, "mymod.fgd").unwrap();
    input.record.remember(&input.game, &d.path, &d.fingerprint(), false);
    for (p, fp) in &r.baseline {
        input.record.remember(&input.game, p, fp, false);
    }
    assert!(scan(&input).offered.is_empty(), "seen and unchanged: nothing offered");
    write(&f, "@PointClass = my_ent : \"Mine\" []\n@PointClass = my_ent2 : \"Mine too\" []\n");
    let r = scan(&input);
    assert_eq!(offered(&r, "mymod.fgd").map(|d| d.status), Some(FgdStatus::New), "changed since seen");
    write(&root.join("bin").join("base.fgd"), &format!("{BASE}@PointClass = info_new : \"New\" []\n"));
    let r = scan(&input);
    let b = offered(&r, "base.fgd").expect("the changed FGD in use is offered");
    assert_eq!(b.status, FgdStatus::Updated);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_ignored_fgd_is_not_offered_even_when_it_changes() {
    let (root, mut input) = game("ignored");
    let f = input.game_dir.clone().unwrap().join("mymod.fgd");
    write(&f, "@PointClass = my_ent : \"Mine\" []\n");
    let r = scan(&input);
    let d = offered(&r, "mymod.fgd").unwrap();
    input.record.remember(&input.game, &d.path, &d.fingerprint(), true);
    write(&f, "@PointClass = my_ent : \"Changed\" []\n");
    let r = scan(&input);
    assert!(offered(&r, "mymod.fgd").is_none());
    assert_eq!(r.ignored.len(), 1);
    assert_eq!(input.record.unignore_all(&input.game), 1);
    assert!(offered(&scan(&input), "mymod.fgd").is_some(), "offered again once forgotten");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn includes_and_bases_come_first_and_missing_ones_are_reported() {
    let (root, mut input) = game("order");
    let gd = input.game_dir.clone().unwrap();
    let extra = root.join("extra");
    write(&extra.join("lib.fgd"), "@BaseClass = LibBase [ health(integer) : \"Health\" : 1 ]\n");
    input.extra_game_dirs.push(extra.clone());
    write(&gd.join("ent.fgd"), "@include \"lib.fgd\"\n@PointClass base(LibBase) = lib_ent : \"Lib\" []\n");
    write(&gd.join("d_user.fgd"), "@PointClass base(CBase) = c_user : \"User\" []\n");
    write(&gd.join("e_cbase.fgd"), "@BaseClass = CBase [ ]\n@PointClass base(CBase) = c_ent : \"C\" []\n");
    write(&gd.join("broken.fgd"), "@include \"nowhere.fgd\"\n@PointClass base(NoSuchBase) = b_ent : \"B\" []\n");
    let r = scan(&input);
    let ent = offered(&r, "ent.fgd").unwrap();
    assert_eq!(ent.include_files, vec![extra.join("lib.fgd")], "found only in another folder: added first");
    assert!(ent.missing_includes.is_empty() && ent.missing_bases.is_empty(), "{ent:?}");
    let broken = offered(&r, "broken.fgd").unwrap();
    assert_eq!(broken.missing_includes, vec!["nowhere.fgd".to_owned()]);
    assert_eq!(broken.missing_bases, vec!["NoSuchBase".to_owned()]);
    let user = offered(&r, "d_user.fgd").unwrap();
    assert!(user.missing_bases.is_empty(), "another offered file defines CBase: {user:?}");
    assert_eq!(user.bases_in_other_files, vec!["CBase".to_owned()]);
    let chosen = vec![user.clone(), ent.clone(), offered(&r, "e_cbase.fgd").unwrap().clone()];
    let order: Vec<String> =
        use_order(&chosen).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(order, ["lib.fgd", "ent.fgd", "e_cbase.fgd", "d_user.fgd"]);
    let lib = offered(&r, "lib.fgd").unwrap().clone();
    let order = use_order(&[ent.clone(), lib]);
    assert_eq!(order[0], extra.join("lib.fgd"));
    assert_eq!(order.len(), 2);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn every_source_is_looked_at_and_configs_are_only_read() {
    let (root, mut input) = game("sources");
    let gd = input.game_dir.clone().unwrap();
    write(&root.join("shared").join("shared.fgd"), "@PointClass = s_ent : \"S\" []\n");
    write(&root.join("bin").join("hammerplusplus").join("hpp_extra.fgd"), "@PointClass = h_ent : \"H\" []\n");
    write(&root.join("bin").join("win64").join("bin64.fgd"), "@PointClass = w_ent : \"W\" []\n");
    let tools = root.join("tools").join("fgds");
    write(&tools.join("listed.fgd"), "@PointClass = l_ent : \"L\" []\n");
    write(&tools.join("beside.fgd"), "@PointClass = n_ent : \"N\" []\n");
    let cfg = root.join("bin").join("hammerplusplus").join("hammerplusplus_gameconfig.txt");
    let text = format!(
        "\"Configs\"\n{{\n\"Games\"\n{{\n\"My mod\"\n{{\n\"GameDir\" \"{}\"\n\"Hammer\"\n{{\n\"GameData0\" \"{}\"\n}}\n}}\n\"Other\"\n{{\n\"GameDir\" \"C:/nowhere\"\n\"Hammer\"\n{{\n\"GameData0\" \"{}\"\n}}\n}}\n}}\n}}\n",
        gd.display(),
        tools.join("listed.fgd").display(),
        root.join("other.fgd").display(),
    );
    write(&cfg, &text);
    let extra = root.join("extra_game");
    write(&extra.join("bin").join("x.fgd"), "@PointClass = x_ent : \"X\" []\n");
    input.extra_game_dirs.push(extra);
    let app = root.join("app");
    write(&app.join("bin").join("app.fgd"), "@PointClass = a_ent : \"A\" []\n");
    input.apps.push((app.clone(), vec![app.join("game")]));
    let r = scan(&input);
    let src = |n: &str| offered(&r, n).map(|d| d.sources.clone()).unwrap_or_default();
    assert_eq!(src("shared.fgd"), vec![FgdSource::SearchPath]);
    assert_eq!(src("hpp_extra.fgd"), vec![FgdSource::HammerPlusPlus]);
    assert_eq!(src("bin64.fgd"), vec![FgdSource::GameBin]);
    assert_eq!(src("listed.fgd"), vec![FgdSource::HammerPlusPlusConfig]);
    assert_eq!(src("beside.fgd"), vec![FgdSource::HammerPlusPlusConfig], "the folder of a listed FGD");
    assert_eq!(src("x.fgd"), vec![FgdSource::ExtraGameDir]);
    assert_eq!(src("app.fgd"), vec![FgdSource::SteamApp]);
    assert_eq!(std::fs::read_to_string(&cfg).unwrap(), text, "the Hammer++ config is never written");
    assert_eq!(config_fgds(&cfg, &gd), vec![tools.join("listed.fgd")], "only the entry of this game");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_scan_never_blocks_the_ui_and_use_reloads() {
    let _lock = crate::testing::lang_lock();
    let (root, input) = game("ui");
    let gd = input.game_dir.clone().unwrap();
    write(&gd.join("mymod.fgd"), "@PointClass = my_ent : \"Mine\" []\n");
    write(&gd.join("other.fgd"), "@PointClass = other_ent : \"Other\" []\n");
    let mut state = crate::testing::test_state();
    let started = Instant::now();
    let slow = input.clone();
    start_with(&mut state, move || {
        std::thread::sleep(Duration::from_millis(400));
        scan(&slow)
    });
    tick(&mut state);
    tick(&mut state);
    assert!(started.elapsed() < Duration::from_millis(200), "start and tick returned at once: {:?}", started.elapsed());
    assert!(state.runtime.fgd_scan.scanning());
    assert!(!state.runtime.fgd_scan.prompt_open);
    assert!(wait(&mut state, Duration::from_secs(20)));
    assert!(state.runtime.fgd_scan.prompt_open);
    assert_eq!(state.runtime.fgd_scan.offer.len(), 2);
    assert_eq!(state.settings.game.fgd_scan.known.len(), 1, "baseline of the FGD in use");
    let mine = gd.join("mymod.fgd");
    let report = use_fgds(&mut state, std::slice::from_ref(&mine)).expect("use");
    assert_eq!(report.added, vec![mine.clone()]);
    assert_eq!(state.settings.game.extra_fgds, vec![mine.clone()]);
    assert!(state.settings_dirty);
    assert!(state.runtime.fgd_scan.prompt_open, "the other file is still offered");
    assert_eq!(ignore_fgds(&mut state, &[gd.join("other.fgd")]), Ok(1));
    assert!(!state.runtime.fgd_scan.prompt_open);
    assert!(use_fgds(&mut state, &[gd.join("nothing.fgd")]).is_err());
    let g = state.settings.game.fgd_scan.find("mod:mymod", &gd.join("other.fgd")).unwrap();
    assert!(g.ignored);
    assert!(!state.settings.game.fgd_scan.find("mod:mymod", &mine).unwrap().ignored);
    let text = toml::to_string(&state.settings).expect("settings write");
    let back: crate::settings::Settings = toml::from_str(&text).expect("settings read");
    assert_eq!(back.game.fgd_scan, state.settings.game.fgd_scan, "the record survives a restart");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_task_is_registered_on_by_default_and_can_be_turned_off() {
    let mut state = crate::testing::test_state();
    let e = crate::automation::entry(TASK_ID).expect("registered");
    assert_eq!(e.kind, crate::automation::EntryKind::Task);
    assert!(enabled(&state));
    crate::automation::set(&mut state.settings.automation, TASK_ID, "interval", "off").unwrap();
    assert!(!enabled(&state));
    request_startup(&mut state);
    assert!(!state.runtime.fgd_scan.rescan, "off: no start-up scan");
}

#[test]
fn search_paths_and_includes_parse() {
    let gd = Path::new("/g/mod");
    let dirs = search_path_dirs(
        "GameInfo { FileSystem { SearchPaths { game+mod |gameinfo_path|. game |all_source_engine_paths|hl2 game hl2/x.vpk platform |all_source_engine_paths|platform game |gameinfo_path|addons/* } } }",
        Some(Path::new("/g")),
        gd,
    );
    assert_eq!(dirs, vec![PathBuf::from("/g/mod"), PathBuf::from("/g").join("hl2")]);
    assert_eq!(include_names("// @include \"no.fgd\"\n  @include \"a.fgd\" // c\n@INCLUDE \"b.fgd\"\n@include \"A.fgd\""), ["a.fgd", "b.fgd"]);
}
/// Read-only dry run against a real settings file: `HP_FGDSCAN_DRY=<settings.toml copy>` (and optionally
/// `HP_FGDSCAN_DRY_MOD=<mod folder>` to point the game's folder at a mod). Prints what would be offered.
#[test]
#[ignore = "reads a real setup: run with HP_FGDSCAN_DRY and --ignored"]
fn dry_run_on_a_real_setup() {
    let Some(path) = std::env::var_os("HP_FGDSCAN_DRY") else { return };
    let mut s = crate::settings::Settings::load_or_default(Path::new(&path));
    if let Some(m) = std::env::var_os("HP_FGDSCAN_DRY_MOD") {
        let id = s.game.active_game().to_owned();
        s.game.game_dirs.insert(id, PathBuf::from(m));
    }
    let input = ScanInput::from_game(&s.game);
    println!("DRY game={} root={:?} game_dir={:?}", input.game, input.root, input.game_dir);
    println!("DRY active={:?}", input.active);
    let r = scan(&input);
    println!("DRY found {} FGDs in {} folders, {} ms", r.found.len(), r.folders, r.millis);
    for (p, src) in &r.found {
        println!("DRY found {} {:?}", p.display(), src);
    }
    for d in &r.offered {
        println!(
            "DRY offer {:?} {} sources={:?} added={} overridden={} point={} brush={} includes={:?} missing_includes={:?} missing_bases={:?} include_files={:?} notes={}",
            d.status, d.path.display(), d.sources, d.classes_added, d.classes_overridden, d.point_classes, d.brush_classes,
            d.includes, d.missing_includes, d.missing_bases, d.include_files, d.notes
        );
    }
    for (p, _) in &r.baseline {
        println!("DRY baseline {}", p.display());
    }
    println!("DRY order {:?}", use_order(&r.offered));
}