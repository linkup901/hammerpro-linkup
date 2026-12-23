use std::path::{Path, PathBuf};

use super::fgdset::{self, FgdRole, SetInput};
use super::*;

struct Fixture {
    dir: PathBuf,
    root: PathBuf,
    mod_dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// An engine folder (bin with halflife2.fgd including base.fgd, the stock compilers, hl2.exe, a Hammer++
/// configuration for the mod) and a mod folder with its own FGDs.
fn fixture(tag: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("hp_modprof_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let root = dir.join("Source SDK Base 2013 Singleplayer");
    let bin = root.join("bin");
    write(&bin.join("base.fgd"), "@BaseClass = Targetname []\n@PointClass base(Targetname) = info_target : \"T\" []\n");
    write(&bin.join("halflife2.fgd"), "@include \"base.fgd\"\n@NPCClass base(Targetname) = npc_zombie : \"Z\" []\n@PointClass = npc_crow : \"C\" []\n");
    write(&bin.join("bs2_virus.fgd"), "@NPCClass = npc_zombie : \"Virus zombie\" []\n@NPCClass = npc_blackhunter : \"BH\" []\n");
    write(&bin.join("blackhunter.fgd"), "@NPCClass = npc_blackhunter : \"BH old\" []\n");
    write(&bin.join("Main.fgd"), "@include \"halflife2.fgd\"\n@include \"bs2_virus.fgd\"\n");
    for exe in ["vbsp.exe", "vvis.exe", "vrad.exe"] {
        write(&bin.join(exe), "");
    }
    write(&root.join("hl2.exe"), "");
    write(&root.join("hl2").join("gameinfo.txt"), "GameInfo { game \"Half-Life 2\" FileSystem { SteamAppId 243730 } }");
    write(&root.join("hl2").join("hl2_textures_dir.vpk"), "");
    let mod_dir = dir.join("Mods").join("MyMod");
    let hl2 = root.join("hl2").display().to_string().replace('\\', "/");
    write(
        &mod_dir.join("gameinfo.txt"),
        &format!(
            "\"GameInfo\"\n{{\n game \"My Mod\"\n type singleplayer_only\n FileSystem\n {{\n  SteamAppId 243730\n  SearchPaths\n  {{\n   Game \"|gameinfo_path|missing.vpk\"\n   Game+Mod \"|gameinfo_path|.\"\n   GameBin \"|gameinfo_path|bin\"\n   Game \"{hl2}/custom/*\"\n   Game \"{hl2}/hl2_textures.vpk\"\n   Game \"{hl2}\"\n   Game \"{hl2}/../gone\"\n  }}\n }}\n}}\n"
        ),
    );
    write(&mod_dir.join("blackhunter.fgd"), "@NPCClass = npc_blackhunter : \"BH\" []\n");
    write(&mod_dir.join("fgd").join("crabby.fgd"), "@include \"nothere.fgd\"\n@NPCClass = npc_crabby : \"Crab\" []\n");
    write(&mod_dir.join("mapsrc").join("a.vmf"), "");
    let cfg = format!(
        "\"Configs\"\n{{\n \"Games\"\n {{\n  \"My Mod (H++)\"\n  {{\n   \"GameDir\" \"{}\"\n   \"Hammer\"\n   {{\n    \"GameData1\" \"{}\"\n    \"GameData0\" \"{}\"\n    \"GameExe\" \"{}\"\n    \"BSP\" \"{}\"\n    \"Vis\" \"{}\"\n    \"Light\" \"{}\"\n    \"MapDir\" \"{}\"\n    \"BSPDir\" \"{}\"\n   }}\n  }}\n }}\n}}\n",
        mod_dir.display(),
        bin.join("bs2_virus.fgd").display(),
        bin.join("blackhunter.fgd").display(),
        root.join("hl2.exe").display(),
        bin.join("vbsp.exe").display(),
        bin.join("vvis.exe").display(),
        bin.join("vrad.exe").display(),
        mod_dir.join("mapsrc").display(),
        mod_dir.join("maps").display(),
    );
    write(&bin.join("hammerplusplus").join("hammerplusplus_gameconfig.txt"), &cfg);
    Fixture { dir, root, mod_dir }
}

#[test]
fn slugs_and_paths() {
    assert_eq!(slug("Black Stasis 2 (TiltShift Preview)"), "black-stasis-2-tiltshift-preview");
    assert_eq!(slug("  "), "mod");
    assert!(is_inside(Path::new("C:/A/b/c.vmf"), Path::new("c:\\a\\B")));
    assert!(!is_inside(Path::new("C:/Ab/c.vmf"), Path::new("C:/A")));
}

#[test]
fn hammer_configs_import_in_gamedata_order() {
    let f = fixture("hammer");
    let configs = hammer::read_all(std::slice::from_ref(&f.root));
    assert_eq!(configs.len(), 1);
    let c = &configs[0];
    assert!(c.plusplus);
    assert_eq!(c.fgds[0].file_name().unwrap(), "blackhunter.fgd", "GameData0 first");
    assert_eq!(c.fgds[1].file_name().unwrap(), "bs2_virus.fgd");
    let p = hammer::profile_of(c);
    assert_eq!(p.source, ProfileSource::HammerPlusPlus);
    assert_eq!(p.compilers.len(), 1);
    assert_eq!(p.compilers[0].steps.len(), 3);
    assert_eq!(p.compiler, p.compilers[0].id);
    assert_eq!(p.map_dirs, vec![f.mod_dir.join("mapsrc")]);
    assert_eq!(p.bsp_dir, None, "the mod's own maps folder is the default");
    assert!(p.game_id.starts_with("dir:"));
}

#[test]
fn gameinfo_is_read_fully() {
    let f = fixture("gameinfo");
    let gi = gameinfo::read(&f.mod_dir, &[]);
    assert_eq!(gi.name(), "My Mod");
    assert_eq!(gi.app_id, 243_730);
    assert_eq!(gi.base_root.as_deref().map(path_key), Some(path_key(&f.root)));
    assert_eq!(gi.base_game_id.as_deref(), Some("sdk2013sp").or(gi.base_game_id.as_deref()));
    assert_eq!(gi.missing_vpks.len(), 1, "{:?}", gi.missing_vpks);
    assert_eq!(gi.vpks.len(), 2, "hl2_textures.vpk exists as _dir.vpk");
    assert_eq!(gi.missing_folders.len(), 1);
    assert!(gi.mounts.iter().any(|m| path_key(m) == path_key(&f.mod_dir)));
    assert!(gi.search_paths.iter().any(|s| s.kind == gameinfo::EntryKind::Wildcard));
    assert_eq!(gi.exe.as_deref().map(path_key), Some(path_key(&f.root.join("hl2.exe"))));
    let none = gameinfo::read(&f.dir, &[]);
    assert!(!none.found);
}

#[test]
fn fgd_set_puts_base_first_and_overrides_last() {
    let f = fixture("fgdset");
    let gi = gameinfo::read(&f.mod_dir, &[]);
    let configs = hammer::read_all(std::slice::from_ref(&f.root));
    let set = fgdset::build(&SetInput::from_gameinfo(&gi, configs[0].fgds.clone()));
    let names: Vec<String> = set.files.iter().map(|x| x.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["halflife2.fgd", "blackhunter.fgd", "crabby.fgd", "bs2_virus.fgd"], "{set:#?}");
    assert_eq!(set.files[0].role, FgdRole::Base);
    assert_eq!(set.files[3].role, FgdRole::Override);
    assert_eq!(set.files[3].overrides, ["npc_zombie"]);
    assert!(is_inside(&set.files[1].path, &f.mod_dir), "the mod's copy of blackhunter.fgd is kept");
    assert_eq!(set.duplicates.len(), 1);
    assert!(set.duplicates[0].differs);
    let zombie = set.clashes.iter().find(|c| c.class == "npc_zombie").unwrap();
    assert_eq!(zombie.winner.file_name().unwrap(), "bs2_virus.fgd");
    let bh = set.clashes.iter().find(|c| c.class == "npc_blackhunter").unwrap();
    assert_eq!(bh.winner.file_name().unwrap(), "bs2_virus.fgd");
    assert_eq!(set.missing_includes.len(), 1);
    assert_eq!(set.missing_includes[0].include, "nothere.fgd");
    assert!(!names.contains(&"base.fgd".to_owned()), "included by halflife2.fgd");
    assert!(!names.contains(&"Main.fgd".to_owned()));
    // The main FGD: include-only, loads in hp-fgd, never overwrites.
    let text = fgdset::main_fgd_text("My Mod", &set);
    assert!(fgdset::is_include_only(&text));
    let out = f.dir.join("out");
    let (a, wrote) = fgdset::write_main_fgd(&out, "My Mod", &text).unwrap();
    assert!(wrote);
    let (b, wrote) = fgdset::write_main_fgd(&out, "My Mod", &text).unwrap();
    assert!(!wrote && a == b, "identical: reused");
    let (c, wrote) = fgdset::write_main_fgd(&out, "My Mod", "// other\n").unwrap();
    assert!(wrote && c != a && c.file_name().unwrap() == "My_Mod-2.fgd");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), text, "the first file is untouched");
    let fgd = hp_fgd::Fgd::load(&a).unwrap().resolve();
    assert_eq!(fgd.class("npc_zombie").map(|z| z.description.as_str()), Some("Virus zombie"));
    assert!(fgd.contains("npc_crabby") && fgd.contains("info_target"));
    let cmp = fgdset::compare(&std::fs::read_to_string(f.root.join("bin").join("Main.fgd")).unwrap(), &set);
    assert_eq!(cmp.only_generated, ["blackhunter.fgd", "crabby.fgd"]);
    assert!(cmp.same_order);
}

#[test]
fn analyse_builds_a_whole_profile() {
    let f = fixture("analyse");
    let configs = hammer::read_all(std::slice::from_ref(&f.root));
    let a = discover::analyse(&f.mod_dir.join("gameinfo.txt"), &[], &configs).unwrap();
    let p = &a.profile;
    assert_eq!(p.name, "My Mod");
    assert_eq!(p.base_app_id, 243_730);
    assert_eq!(p.fgds.len(), 4);
    assert_eq!(p.compilers.len(), 1);
    assert!(p.game_exe.is_some());
    assert!(a.hammer_config.is_some());
    assert!(discover::analyse(&f.dir, &[], &configs).is_err());
    let mut q = p.clone();
    let out = f.dir.join("profiles");
    let (main, _) = discover::generate_main_fgd(&mut q, &a.fgds, &out).unwrap();
    assert!(main.starts_with(out.join(&q.id)));
    assert_eq!(q.main_fgd.as_deref(), Some(main.as_path()));
}

#[test]
fn migration_makes_the_first_profile_and_switching_keeps_mods_apart() {
    let mut s = Settings::default();
    s.game.game = "ep2".into();
    s.game.extra_fgds = vec!["C:/fgd/a.fgd".into()];
    s.compile.game_args = "-dev".into();
    s.automation.quiet = Some(true);
    assert!(needs_migration(&s));
    s.migrate();
    assert!(!needs_migration(&s));
    assert_eq!(s.mod_profiles.profiles.len(), 1);
    let first = s.mod_profiles.active().unwrap().clone();
    assert_eq!(first.source, ProfileSource::Migrated);
    assert_eq!(first.fgds, s.game.extra_fgds);
    assert!(!migrate(&mut s), "only once");
    let mut other = ModProfile::for_game_dir("Other", Path::new("C:/Mods/Other"));
    other.fgds = vec!["C:/Mods/Other/o.fgd".into()];
    other.launch_args = "-console".into();
    let id = s.mod_profiles.add(other).unwrap();
    assert!(switch_settings(&mut s, &id).unwrap());
    assert_eq!(s.game.extra_fgds, vec![PathBuf::from("C:/Mods/Other/o.fgd")]);
    assert_eq!(s.compile.game_args, "-console");
    assert_eq!(s.automation.quiet, None);
    assert_eq!(s.game.game, "dir:C:/Mods/Other");
    s.compile.game_args = "-console -w 1280".into();
    assert!(switch_settings(&mut s, &first.id).unwrap());
    assert_eq!(s.compile.game_args, "-dev");
    assert_eq!(s.automation.quiet, Some(true));
    assert_eq!(s.mod_profiles.find(&id).unwrap().launch_args, "-console -w 1280", "captured when leaving");
    assert!(!switch_settings(&mut s, &first.id).unwrap());
    assert!(switch_settings(&mut s, "nope").is_err());
    assert!(remove_profile(&mut s, &first.id).is_err(), "not the active one");
    assert!(remove_profile(&mut s, &id).is_ok());
    let text = toml::to_string_pretty(&s).unwrap();
    let back: Settings = toml::from_str(&text).unwrap();
    assert_eq!(back.mod_profiles, s.mod_profiles);
}

#[test]
fn settings_file_is_backed_up_before_the_conversion() {
    let dir = std::env::temp_dir().join(format!("hp_modprof_backup_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.toml");
    std::fs::write(&path, "[game]\ngame = \"tf\"\n").unwrap();
    let s = Settings::load_or_default(&path);
    assert_eq!(s.mod_profiles.profiles.len(), 1);
    let none = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("pre-modprofiles")).count();
    assert_eq!(none, 0, "loading alone writes nothing");
    s.save(&path).unwrap();
    let backups: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("pre-modprofiles")).collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(std::fs::read_to_string(backups[0].path()).unwrap(), "[game]\ngame = \"tf\"\n");
    s.save(&path).unwrap();
    let again = Settings::load_or_default(&path);
    again.save(&path).unwrap();
    let n = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("pre-modprofiles")).count();
    assert_eq!(n, 1, "no second backup once converted");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn maps_pick_their_profile() {
    let mut ps = ModProfilesSettings::default();
    let mut a = ModProfile::for_game_dir("A", Path::new("C:/Mods/A"));
    a.map_dirs = vec!["C:/Maps".into()];
    let mut b = ModProfile::for_game_dir("B", Path::new("C:/Mods/B"));
    b.map_dirs = vec!["C:/Maps".into()];
    let c = ModProfile::for_game_dir("C", Path::new("C:/Maps/Deep/C"));
    ps.add(a).unwrap();
    ps.add(b).unwrap();
    ps.add(c).unwrap();
    assert_eq!(pick_for_map(&ps, Path::new("C:/Mods/A/mapsrc/x.vmf"), None), MapPick::One("a".into()));
    assert_eq!(pick_for_map(&ps, Path::new("C:/Mods/B/maps/x.vmf"), None), MapPick::One("b".into()));
    assert_eq!(pick_for_map(&ps, Path::new("C:/Maps/x.vmf"), None), MapPick::Ambiguous(vec!["a".into(), "b".into()]));
    assert_eq!(pick_for_map(&ps, Path::new("C:/Maps/x.vmf"), Some("b")), MapPick::One("b".into()), "the sidecar id wins");
    assert_eq!(pick_for_map(&ps, Path::new("C:/Maps/Deep/C/maps/x.vmf"), None), MapPick::One("c".into()), "deepest folder");
    assert_eq!(pick_for_map(&ps, Path::new("D:/x.vmf"), None), MapPick::None);
}

#[test]
fn profiles_export_and_import_with_relative_paths() {
    let f = fixture("portable");
    let configs = hammer::read_all(std::slice::from_ref(&f.root));
    let a = discover::analyse(&f.mod_dir, &[], &configs).unwrap();
    let roots = portable::Roots { mod_dir: None, libraries: vec![f.dir.clone()], appdata: None, home: None };
    let text = portable::export(&a.profile, &roots).unwrap();
    assert!(!text.contains(&f.dir.display().to_string().replace('\\', "/")), "{text}");
    assert!(text.contains("$steam/Mods/MyMod") && text.contains("$mod/blackhunter.fgd"), "{text}");
    // Another PC: the library is somewhere else.
    let other = f.dir.join("elsewhere");
    let (p, notes) = portable::import(&text, &portable::Roots { libraries: vec![other.clone()], ..Default::default() }, None).unwrap();
    assert_eq!(path_key(&p.game_dir), path_key(&other.join("Mods").join("MyMod")));
    assert!(p.unresolved && !notes.is_empty());
    let (p, _) = portable::import(&text, &roots, None).unwrap();
    assert_eq!(path_key(&p.game_dir), path_key(&f.mod_dir));
    assert_eq!(p.fgds.iter().map(|x| path_key(x)).collect::<Vec<_>>(), a.profile.fgds.iter().map(|x| path_key(x)).collect::<Vec<_>>());
    assert!(!p.unresolved);
    assert_eq!(p.source, ProfileSource::Imported);
    assert!(portable::import("format = \"x\"", &roots, None).is_err());
}

#[test]
fn health_reports_problems_with_fixes() {
    let f = fixture("health");
    let configs = hammer::read_all(std::slice::from_ref(&f.root));
    let mut p = discover::analyse(&f.mod_dir, &[], &configs).unwrap().profile;
    p.extra_game_dirs.push(f.dir.join("nope"));
    p.game_exe = Some(f.dir.join("none.exe"));
    let r = health::check(&p, &[]);
    let ids: Vec<&str> = r.problems.iter().map(|x| x.id).collect();
    for want in ["vpk_missing", "search_path_missing", "fgd_include_missing", "fgd_class_clash", "extra_folder_missing", "exe_missing", "no_main_fgd"] {
        assert!(ids.contains(&want), "{want} in {ids:?}");
    }
    assert_eq!(r.compilers.len(), 1);
    assert!(r.compilers[0].1, "compilers found");
    let out = f.dir.join("profiles");
    health::fix(&mut p, health::FixKind::RemoveMissingMounts, None, &[], &out).unwrap();
    assert!(p.extra_game_dirs.is_empty());
    health::fix(&mut p, health::FixKind::UseBaseExe, None, &[], &out).unwrap();
    assert!(p.game_exe.as_ref().unwrap().is_file());
    health::fix(&mut p, health::FixKind::GenerateMainFgd, None, &[], &out).unwrap();
    assert!(p.main_fgd.as_ref().unwrap().is_file());
    p.compilers[0].steps[0].exe = "C:/none/vbsp.exe".into();
    let r = health::check(&p, &[]);
    assert!(r.problems.iter().any(|x| x.id == "compiler_missing"));
    health::fix(&mut p, health::FixKind::UseStockCompilers, None, &[], &out).unwrap();
    assert!(!health::check(&p, &[]).problems.iter().any(|x| x.id == "compiler_missing" || x.id == "exe_missing"));
    let mut gone = p.clone();
    gone.game_dir = f.dir.join("gone");
    assert!(health::check(&gone, &[]).problems.iter().any(|x| x.id == "gameinfo_missing" && x.fix == health::FixKind::PickGameDir));
    health::fix(&mut gone, health::FixKind::PickGameDir, Some(&f.mod_dir), &[], &out).unwrap();
    assert_eq!(gone.game_dir, f.mod_dir);
    assert!(health::FixKind::from_id("rebuild_fgds").is_some());
}

#[test]
fn scan_finds_mods_without_a_profile() {
    let f = fixture("scan");
    let lib = f.dir.join("Lib");
    write(&lib.join("steamapps").join("sourcemods").join("ModA").join("gameinfo.txt"), "GameInfo { game \"Mod A\" }");
    write(&lib.join("steamapps").join("common").join("Half-Life 2").join("hl2").join("gameinfo.txt"), "GameInfo { game \"HL2\" }");
    write(&lib.join("steamapps").join("common").join("Some Game").join("cool").join("gameinfo.txt"), "GameInfo { game \"Cool\" }");
    let input = discover::ScanInput {
        libraries: vec![lib.clone()],
        used_before: vec![f.mod_dir.clone(), f.dir.clone()],
        known: vec![],
        ignored: vec![lib.join("steamapps").join("common").join("Some Game").join("cool")],
        hammer_roots: vec![f.root.clone()],
        classifier: Default::default(),
    };
    let r = discover::scan(&input);
    let names: Vec<&str> = r.found.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Mod A", "My Mod"], "{r:?}");
    assert_eq!(r.found[1].found_in, "hammer_config");
    let mut state = crate::testing::test_state();
    discover::start_with(&mut state, move || discover::scan(&input));
    assert!(discover::wait(&mut state, std::time::Duration::from_secs(30)));
    assert_eq!(state.runtime.mod_profiles.offer.len(), 2);
    let dir_a = lib.join("steamapps").join("sourcemods").join("ModA");
    discover::ignore(&mut state, &dir_a).unwrap();
    assert_eq!(state.settings.mod_profiles.ignored.len(), 1);
    assert_eq!(discover::not_now(&mut state, None), 1);
    assert!(state.runtime.mod_profiles.offer.is_empty());
}

/// Read-only dry run on a real PC: `HP_MODPROF_DRYRUN=<out folder>` and optionally `HP_MODPROF_SETTINGS=<copy of
/// settings.toml>`, `HP_MODPROF_MOD=<mod folder>`, `HP_MODPROF_COMPARE=<main FGD>`. Writes only in the out folder.
#[test]
#[ignore]
fn dry_run_real_pc() {
    let Ok(out) = std::env::var("HP_MODPROF_DRYRUN") else { return };
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let libraries = hp_fs::detect_steam_libraries();
    let roots = hammer::engine_roots(&libraries);
    let configs = hammer::read_all(&roots);
    let mut report = serde_json::json!({
        "libraries": libraries, "engine_roots_with_bin": roots.len(),
        "hammer_configs": configs.iter().map(|c| serde_json::json!({ "name": c.name, "file": c.file, "plusplus": c.plusplus, "game_dir": c.game_dir, "fgds": c.fgds, "exe": c.game_exe, "bsp": c.bsp, "vis": c.vis, "light": c.light, "map_dir": c.map_dir, "bsp_dir": c.bsp_dir })).collect::<Vec<_>>(),
        "imported_profiles": configs.iter().map(|c| { let p = hammer::profile_of(c); serde_json::json!({ "id": p.id, "name": p.name, "game_id": p.game_id, "fgds": p.fgds.len(), "compiler": p.compiler }) }).collect::<Vec<_>>(),
    });
    if let Ok(settings) = std::env::var("HP_MODPROF_SETTINGS") {
        let copy = PathBuf::from(settings);
        let before = std::fs::read(&copy).unwrap();
        let s = Settings::load_or_default(&copy);
        report["migration"] = serde_json::json!({
            "profiles": s.mod_profiles.profiles.iter().map(|p| serde_json::json!({ "id": p.id, "name": p.name, "game_id": p.game_id, "game_dir": p.game_dir, "fgds": p.fgds, "main_fgd": p.main_fgd, "compilers": p.compilers.len(), "compiler": p.compiler, "presets": p.named_presets.len(), "launch_args": p.launch_args, "recent": p.recent_maps.len() })).collect::<Vec<_>>(),
            "active": s.mod_profiles.active,
            "copy_unchanged_on_disk": std::fs::read(&copy).unwrap() == before,
        });
        let mut s2 = s.clone();
        let mut added = 0;
        for c in &configs {
            if s2.mod_profiles.by_game_dir(&c.game_dir).is_none() && s2.mod_profiles.add(hammer::profile_of(c)).is_ok() {
                added += 1;
            }
        }
        report["migration"]["after_hammer_import"] = serde_json::json!({ "added": added, "total": s2.mod_profiles.profiles.len() });
        let scan = discover::scan(&discover::ScanInput::from_settings(&s2));
        report["scan_after_import"] = serde_json::to_value(&scan).unwrap();
    }
    let scan = discover::scan(&discover::ScanInput { libraries: libraries.clone(), hammer_roots: roots.clone(), ..Default::default() });
    report["scan_no_profiles"] = serde_json::to_value(&scan).unwrap();
    if let Ok(m) = std::env::var("HP_MODPROF_MOD") {
        let a = discover::analyse(Path::new(&m), &libraries, &configs).unwrap();
        let mut p = a.profile.clone();
        let (main, written) = discover::generate_main_fgd(&mut p, &a.fgds, &out.join("profiles")).unwrap();
        report["mod"] = serde_json::json!({
            "gameinfo": a.gameinfo, "fgd_set": a.fgds, "hammer_config": a.hammer_config.as_ref().map(|c| c.name.clone()),
            "profile": { "id": p.id, "name": p.name, "game_id": p.game_id, "base_app_id": p.base_app_id, "base_game": p.base_game, "base_root": p.base_root, "fgds": p.fgds, "compilers": p.compilers.iter().map(|c| c.name.clone()).collect::<Vec<_>>(), "exe": p.game_exe, "map_dirs": p.map_dirs, "bsp_dir": p.maps_dir(), "launch_args": p.launch_args },
            "main_fgd": main, "main_fgd_written": written, "main_fgd_text": std::fs::read_to_string(&main).unwrap(),
        });
        if let Ok(c) = std::env::var("HP_MODPROF_COMPARE") {
            let text = std::fs::read_to_string(&c).unwrap();
            report["mod"]["compare"] = serde_json::to_value(fgdset::compare(&text, &a.fgds)).unwrap();
            let theirs = hp_fgd::Fgd::load(&c).unwrap().resolve();
            let ours = hp_fgd::Fgd::load(&main).unwrap().resolve();
            let mut diff: Vec<String> = theirs.iter().map(|x| x.name.clone()).filter(|n| !ours.contains(n)).collect();
            diff.sort();
            let mut extra: Vec<String> = ours.iter().map(|x| x.name.clone()).filter(|n| !theirs.contains(n)).collect();
            extra.sort();
            let mut desc_diff = Vec::new();
            for x in theirs.iter() {
                if let Some(o) = ours.class(&x.name) && o.description != x.description {
                    desc_diff.push(x.name.clone());
                }
            }
            desc_diff.sort();
            report["mod"]["compare_resolved"] = serde_json::json!({ "classes_theirs": theirs.len(), "classes_ours": ours.len(), "missing_in_ours": diff, "extra_in_ours": extra, "different_winner_description": desc_diff });
        }
        let h = health::check(&p, &libraries);
        report["health"] = serde_json::json!({
            "gameinfo_ok": h.gameinfo_ok, "static_props": h.static_props, "expected": h.expected_static_props,
            "compilers": h.compilers, "problems": h.problems.iter().map(|x| serde_json::json!({ "id": x.id, "level": x.level, "text": x.text, "fix": x.fix.id() })).collect::<Vec<_>>(),
        });
        let text = portable::export(&p, &portable::Roots::system(None)).unwrap();
        std::fs::write(out.join("bs2.cseetmod"), &text).unwrap();
        let (back, notes) = portable::import(&text, &portable::Roots::system(None), None).unwrap();
        report["portable"] = serde_json::json!({ "same_game_dir": path_key(&back.game_dir) == path_key(&p.game_dir), "same_fgds": back.fgds == p.fgds, "unresolved": back.unresolved, "notes": notes });
    }
    std::fs::write(out.join("dryrun.json"), serde_json::to_string_pretty(&report).unwrap()).unwrap();
}