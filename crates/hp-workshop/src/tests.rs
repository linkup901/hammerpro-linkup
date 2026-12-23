use std::path::PathBuf;

use super::*;

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hp_workshop_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A tiny VBSP v20 with an entity lump, one material and an sprp v6 lump with one model.
fn tiny_bsp(entities: &str, material: &str, model: &str) -> Vec<u8> {
    let lumps: Vec<(usize, Vec<u8>)> = vec![(0, format!("{entities}\0").into_bytes()), (43, format!("{material}\0").into_bytes())];
    let mut out = vec![0u8; 8 + 64 * 16 + 4];
    out[0..4].copy_from_slice(b"VBSP");
    out[4..8].copy_from_slice(&20i32.to_le_bytes());
    for (i, data) in lumps {
        let ofs = out.len() as u32;
        out.extend_from_slice(&data);
        let h = 8 + i * 16;
        out[h..h + 4].copy_from_slice(&ofs.to_le_bytes());
        out[h + 4..h + 8].copy_from_slice(&(data.len() as u32).to_le_bytes());
    }
    let gofs = out.len();
    let sprp_ofs = gofs + 4 + 16;
    let mut sprp = Vec::new();
    sprp.extend_from_slice(&1i32.to_le_bytes());
    let mut name = [0u8; 128];
    name[..model.len()].copy_from_slice(model.as_bytes());
    sprp.extend_from_slice(&name);
    let mut gl = Vec::new();
    gl.extend_from_slice(&1i32.to_le_bytes());
    gl.extend_from_slice(&u32::from_be_bytes(*b"sprp").to_le_bytes());
    gl.extend_from_slice(&0u16.to_le_bytes());
    gl.extend_from_slice(&6u16.to_le_bytes());
    gl.extend_from_slice(&(sprp_ofs as u32).to_le_bytes());
    gl.extend_from_slice(&(sprp.len() as u32).to_le_bytes());
    let glen = (gl.len() + sprp.len()) as u32;
    out.extend_from_slice(&gl);
    out.extend_from_slice(&sprp);
    let h = 8 + 35 * 16;
    out[h..h + 4].copy_from_slice(&(gofs as u32).to_le_bytes());
    out[h + 4..h + 8].copy_from_slice(&glen.to_le_bytes());
    out
}

fn write(root: &std::path::Path, rel: &str, data: &[u8]) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
}

fn fixture(tag: &str) -> (PathBuf, PathBuf) {
    let root = scratch(&format!("mod_{tag}"));
    let ents = r#"{ "classname" "worldspawn" } { "classname" "my_custom_ent" "targetname" "x" } { "classname" "trigger_changelevel" "map" "mymod_c" "landmark" "lm" } { "classname" "ambient_generic" "message" "mymod/wind.wav" }"#;
    write(&root, "maps/mymod_a.bsp", &tiny_bsp(ents, "rock/rock01", "models/props/crate.mdl"));
    write(&root, "maps/mymod_b.bsp", &tiny_bsp(r#"{ "classname" "worldspawn" }"#, "mymod/wall", "models/mymod/barrel.mdl"));
    write(&root, "materials/rock/rock01.vmt", b"\"LightmappedGeneric\"\n{\n\t\"$basetexture\" \"rock/rock01\"\n\t\"$detail\" \"detail/noise\"\n}\n");
    write(&root, "materials/rock/rock01.vtf", b"VTF0");
    write(&root, "materials/detail/noise.vtf", b"VTF0");
    write(&root, "materials/mymod/wall.vmt", b"\"MyFancyShader\" { \"$basetexture\" \"mymod/wall\" }");
    write(&root, "materials/mymod/wall.vtf", b"VTF0");
    write(&root, "materials/unused/thing.vtf", b"VTF0VTF0");
    write(&root, "sound/mymod/wind.wav", b"RIFF");
    write(&root, "scripts/weapon_pistol.txt", b"WeaponData { }");
    write(&root, "cfg/chapter1.cfg", b"map mymod_a");
    write(&root, "bin/server.dll", b"MZ");
    write(&root, "mymod.fgd", b"@PointClass = my_custom_ent : \"custom\" []\n");
    let game = scratch(&format!("game_{tag}"));
    write(&game, "bin/halflife2.fgd", b"@PointClass = trigger_changelevel : \"x\" []\n@PointClass = ambient_generic : \"x\" []\n");
    (root, game)
}

fn walk(p: &std::path::Path) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push((path.display().to_string(), e.metadata().map(|m| m.len()).unwrap_or(0)));
        }
    }
    out.sort();
    out
}

#[test]
fn rules_table_parses_and_has_sources() {
    assert!(rules().len() >= 6);
    for t in rules() {
        assert!(!t.sources.is_empty(), "{} has no sources", t.id);
        assert!(t.sources.iter().all(|s| s.url.starts_with("http") || s.url.starts_with("local:")));
    }
    let hl2 = target("hl2").unwrap();
    assert!(hl2.allows("maps/x.bsp") && !hl2.allows("bin/client.dll"));
    let gmod = target("gmod").unwrap();
    assert!(gmod.allows("materials/a.vmt") && !gmod.allows("bin/a.dll"));
}
#[test]
fn audit_finds_code_shaders_overrides_and_chain() {
    let (root, game) = fixture("audit");
    let opts = AuditOptions {
        target: "hl2".into(),
        mod_dir: root.clone(),
        maps: vec!["mymod_a".into()],
        game_install: Some(game.clone()),
        prefix: Some("mymod".into()),
        ..Default::default()
    };
    let r = run_audit(&opts).unwrap();
    let ids: Vec<&str> = r.items.iter().map(|i| i.id.as_str()).collect();
    for want in ["custom_entities", "chain_outside", "custom_code", "chapters_menu", "unprefixed", "unused_assets", "release_shape"] {
        assert!(ids.contains(&want), "{want} missing from {ids:?}");
    }
    let m = &r.maps[0];
    assert_eq!(m.bsp_version, Some(20));
    assert_eq!(m.sprp_version, Some(6));
    assert_eq!(m.custom_entities, vec!["my_custom_ent".to_owned()]);
    assert!(r.shipped.contains(&"materials/detail/noise.vtf".to_owned()), "{:?}", r.shipped);
    assert!(r.shipped.contains(&"sound/mymod/wind.wav".to_owned()));
    assert_eq!(r.shape, Shape::FullModOnly);
    let r2 = run_audit(&AuditOptions { maps: vec!["mymod_b".into()], ..opts.clone() }).unwrap();
    assert!(r2.items.iter().any(|i| i.id == "custom_shaders"));
    let both = run_audit(&AuditOptions { maps: Vec::new(), ..opts }).unwrap();
    assert_eq!(both.scope, "campaign");
    assert_eq!(both.maps.len(), 2);
    assert!(r.to_markdown(&|_, _| false).contains("Recommended release shape"));
}

#[test]
fn fixes_touch_only_staging_and_rename_textures() {
    let (root, game) = fixture("fix");
    let opts = AuditOptions {
        target: "hl2".into(),
        mod_dir: root.clone(),
        maps: vec!["mymod_a".into()],
        game_install: Some(game),
        prefix: Some("mymod".into()),
        ..Default::default()
    };
    let r = run_audit(&opts).unwrap();
    let before = walk(&root);
    assert!(apply_fixes(&r, &FixOptions { staging: root.join("staging"), ..Default::default() }).is_err(), "staging inside the mod is refused");
    let staging = scratch("staging");
    let dry = apply_fixes(&r, &FixOptions { staging: staging.clone(), dry_run: true, ..Default::default() }).unwrap();
    assert!(dry.copied_files > 0);
    assert!(!staging.join("mymod").exists(), "dry run writes nothing");
    let mut decisions = std::collections::BTreeMap::new();
    decisions.insert("pack_format".to_owned(), "both".to_owned());
    let res = apply_fixes(&r, &FixOptions { staging: staging.clone(), decisions, ..Default::default() }).unwrap();
    assert!(res.renamed.iter().any(|(a, b)| a == "materials/detail/noise.vtf" && b == "materials/mymod/detail/noise.vtf"), "{:?}", res.renamed);
    let vmt = std::fs::read_to_string(staging.join("mymod/materials/rock/rock01.vmt")).unwrap();
    assert!(vmt.contains("mymod/detail/noise"), "{vmt}");
    assert!(!staging.join("mymod/cfg/chapter1.cfg").exists());
    assert!(staging.join("mymod.vpk").is_file());
    assert!(std::path::Path::new(&res.thumbnails[0]).is_file());
    assert_eq!(before, walk(&root), "the mod folder is unchanged");
    let mut cl = Checklist::default();
    cl.sync(&r);
    cl.set("store_page", true).unwrap();
    cl.decide("release_shape", "full_mod_only");
    cl.sync(&r);
    assert!(cl.is_done("store_page", None) && cl.is_done("release_shape", None));
    assert!(cl.to_markdown(&r).contains("Checklist by map"));
}

#[test]
fn vmt_parsing_and_rewrite() {
    assert_eq!(scan::vmt_shader("\"VertexLitGeneric\" { \"$basetexture\" \"a/b\" }"), "vertexlitgeneric");
    let out = fix::rewrite_vmt("\"x\"\n{\n\t\"$basetexture\" \"A/B\"\n}\n", &[("a/b".into(), "p/a/b".into())]).unwrap();
    assert!(out.contains("\"p/a/b\""));
    assert!(audit::has_prefix("materials/bs2_rocks/a.vtf", "bs2"));
    assert!(!audit::has_prefix("materials/rocks/a.vtf", "bs2"));
    assert_eq!(audit::suggest_prefix(&["bs2_a".into(), "bs2_b".into(), "sst_c".into()]), "bs2");
}

#[test]
fn texture_paths_with_spaces_are_kept() {
    // Through the audit: the texture ships and is not listed as unused (strip_unused would drop it otherwise).
    let (root, game) = fixture("spaces");
    let ents = r#"{ "classname" "worldspawn" } { "classname" "prop_dynamic" "model" "models/my mod/old crate.mdl" "origin" "0 0 0" }"#;
    write(&root, "maps/mymod_s.bsp", &tiny_bsp(ents, "my mod/wall 01", "models/props/crate.mdl"));
    write(&root, "materials/my mod/wall 01.vmt", b"\"LightmappedGeneric\" { \"$basetexture\" \"my mod/wall 01\" }");
    write(&root, "materials/my mod/wall 01.vtf", b"VTF0");
    write(&root, "models/my mod/old crate.mdl", b"IDST");
    let opts = AuditOptions {
        target: "hl2".into(),
        mod_dir: root,
        maps: vec!["mymod_s".into()],
        game_install: Some(game),
        prefix: Some("mymod".into()),
        ..Default::default()
    };
    let r = run_audit(&opts).unwrap();
    for p in ["materials/my mod/wall 01.vmt", "materials/my mod/wall 01.vtf", "models/my mod/old crate.mdl"] {
        assert!(r.shipped.contains(&p.to_owned()), "{p} not shipped: {:?}", r.shipped);
    }
    let unused = r.items.iter().find(|i| i.id == "unused_assets").map(|i| i.files.clone()).unwrap_or_default();
    assert!(!unused.iter().any(|f| f.contains("wall 01")), "{unused:?}");
}

/// Black Stasis 2 against stock HL2 when both are on this PC (read only).
#[test]
#[ignore = "needs the BS2 mod folder and HL2 installed"]
fn real_bs2_audit() {
    let m = PathBuf::from(r"C:\Users\linkup\Desktop\MountainPassMap\bs2maps\BS2 clips\BS2-TiltShift-Preview");
    if !m.is_dir() {
        return;
    }
    let r = run_audit(&AuditOptions { target: "hl2".into(), mod_dir: m, maps: vec!["bs2_mansion_hall".into()], ..Default::default() }).unwrap();
    eprintln!("{}", r.to_markdown(&|_, _| false));
}
#[test]
fn stock_model_overrides_list_every_companion_file() {
    let (root, game) = fixture("companions");
    let exts = [".mdl", ".vvd", ".dx90.vtx", ".dx80.vtx", ".sw.vtx", ".phy", ".ani"];
    for ext in exts {
        write(&root, &format!("models/props/crate{ext}"), b"IDST");
    }
    let stock_src = scratch("companions_stock_src");
    let mut files = Vec::new();
    for ext in exts {
        let p = stock_src.join(format!("crate{ext}"));
        std::fs::write(&p, b"stock").unwrap();
        files.push((format!("models/props/crate{ext}"), p));
    }
    std::fs::create_dir_all(game.join("hl2")).unwrap();
    hp_vpk::write_vpk(&game.join("hl2/hl2_misc_dir.vpk"), &files).unwrap();
    let opts = AuditOptions {
        target: "hl2".into(),
        mod_dir: root,
        maps: vec!["mymod_a".into()],
        game_install: Some(game),
        prefix: Some("mymod".into()),
        ..Default::default()
    };
    let r = run_audit(&opts).unwrap();
    let over = r.items.iter().find(|i| i.id == "stock_overrides").expect("stock_overrides item");
    for ext in exts {
        let p = format!("models/props/crate{ext}");
        assert!(r.shipped.contains(&p), "{p} not shipped: {:?}", r.shipped);
        assert!(over.files.contains(&p), "{p} not in the override list: {:?}", over.files);
    }
    assert_eq!(
        scan::model_companions("models/a/b.mdl"),
        ["models/a/b.vvd", "models/a/b.dx90.vtx", "models/a/b.dx80.vtx", "models/a/b.sw.vtx", "models/a/b.vtx", "models/a/b.phy", "models/a/b.ani"]
    );
}

/// 2.5.3 ticks: a file unticked in Map assets is left out on purpose, so it is neither missing nor unused and
/// never reaches the staging copy; the audit says which unticked files the release still needs.
#[test]
fn unticked_map_assets_are_left_out_not_missing_or_stripped() {
    use std::collections::BTreeSet;
    let (root, game) = fixture("ticks");
    let opts = AuditOptions {
        target: "hl2".into(),
        mod_dir: root,
        maps: vec!["mymod_a".into()],
        game_install: Some(game),
        prefix: Some("mymod".into()),
        ..Default::default()
    };
    let noise = "materials/detail/noise.vtf".to_owned();
    let crate_mdl = "models/props/crate.mdl".to_owned();
    let base = run_audit(&opts).unwrap();
    assert!(base.shipped.contains(&noise) && base.left_out.is_empty() && base.ticks.iter().all(|t| !t.ship));
    let missing = |r: &Report| r.items.iter().find(|i| i.id == "missing_assets").map(|i| i.files.clone()).unwrap_or_default();
    assert!(missing(&base).contains(&crate_mdl), "{:?}", missing(&base));
    let un: BTreeSet<String> = [noise.clone(), crate_mdl.clone()].into();
    let r = run_audit_with(&opts, &|_, g| closure::expand_unticked(g, &un)).unwrap();
    assert!(!r.shipped.contains(&noise) && !r.unused.contains(&noise));
    assert!(r.left_out.contains(&noise) && r.left_out.contains(&crate_mdl), "{:?}", r.left_out);
    assert!(!missing(&r).contains(&crate_mdl), "an unticked entry is not reported missing");
    assert!(r.items.iter().any(|i| i.id == "left_out" && i.files.contains(&noise)));
    assert!(r.ticks.iter().any(|t| t.file == noise && t.ship), "{:?}", r.ticks);
    let staging = scratch("ticks_staging");
    let res = apply_fixes(&r, &FixOptions { staging: staging.clone(), fixes: vec!["pack".into()], ..Default::default() }).unwrap();
    assert!(res.copied_files > 0);
    assert!(staging.join("mymod/materials/rock/rock01.vtf").is_file());
    assert!(!staging.join("mymod/materials/detail/noise.vtf").exists(), "left out even when unused files are kept");
    // Unticking a material takes the textures only it uses.
    let un: BTreeSet<String> = ["materials/rock/rock01.vmt".to_owned()].into();
    let r = run_audit_with(&opts, &|_, g| closure::expand_unticked(g, &un)).unwrap();
    for p in ["materials/rock/rock01.vmt", "materials/rock/rock01.vtf", "materials/detail/noise.vtf"] {
        assert!(r.left_out.contains(&p.to_owned()), "{p}: {:?}", r.left_out);
    }
}

/// Saved data from before the resolver change (no left_out / ticks fields) loads unchanged.
#[test]
fn reports_and_checklists_saved_before_the_resolver_change_still_load() {
    let (root, game) = fixture("oldjson");
    let opts = AuditOptions { target: "hl2".into(), mod_dir: root, maps: vec!["mymod_a".into()], game_install: Some(game), ..Default::default() };
    let r = run_audit(&opts).unwrap();
    let mut v = serde_json::to_value(&r).unwrap();
    v.as_object_mut().unwrap().remove("left_out");
    v.as_object_mut().unwrap().remove("ticks");
    let back: Report = serde_json::from_value(v).unwrap();
    assert!(back.left_out.is_empty() && back.ticks.is_empty());
    assert_eq!(back.shipped, r.shipped);
    let old = r#"{"target":"hl2","mod_dir":"x","runs":2,"entries":{"store_page":{"title":"Store page","map":null,"kind":"user","severity":"info","done":true,"status":"ticked"}},"decisions":{"release_shape":"full_mod_only"}}"#;
    let cl: Checklist = serde_json::from_str(old).unwrap();
    assert!(cl.is_done("store_page", None) && cl.runs == 2);
    assert_eq!(cl.decisions["release_shape"], "full_mod_only");
}

/// The resolver follows what the old scanner did not: include materials and the stock side of a lookup.
#[test]
fn the_resolver_follows_includes_and_knows_stock_files() {
    let (root, game) = fixture("resolver");
    write(&root, "maps/mymod_r.bsp", &tiny_bsp(r#"{ "classname" "worldspawn" "skyname" "mysky" }"#, "mymod/patch", "models/props/stock.mdl"));
    write(&root, "materials/mymod/patch.vmt", b"\"patch\" { \"include\" \"materials/mymod/base.vmt\" \"insert\" { \"$detailscale\" \"4 4\" } }");
    write(&root, "materials/mymod/base.vmt", b"\"LightmappedGeneric\" { \"$basetexture\" \"mymod/base tex\" \"$envmap\" \"env_cubemap\" \"$color\" \"1 1 1\" }");
    write(&root, "materials/mymod/base tex.vtf", b"VTF0");
    for side in ["up", "dn", "lf", "rt", "ft", "bk"] {
        write(&root, &format!("materials/skybox/mysky{side}.vmt"), b"\"UnlitGeneric\" { \"$basetexture\" \"skybox/mysky\" }");
    }
    write(&root, "materials/skybox/mysky.vtf", b"VTF0");
    let src = scratch("resolver_stock_src");
    let mut files = Vec::new();
    for name in ["models/props/stock.mdl", "models/props/stock.vvd", "models/props/stock.dx90.vtx"] {
        let p = src.join(name.replace('/', "_"));
        std::fs::write(&p, b"IDST").unwrap();
        files.push((name.to_owned(), p));
    }
    std::fs::create_dir_all(game.join("hl2")).unwrap();
    hp_vpk::write_vpk(&game.join("hl2/hl2_misc_dir.vpk"), &files).unwrap();
    let opts = AuditOptions { target: "hl2".into(), mod_dir: root, maps: vec!["mymod_r".into()], game_install: Some(game), prefix: Some("mymod".into()), ..Default::default() };
    let r = run_audit(&opts).unwrap();
    for p in ["materials/mymod/patch.vmt", "materials/mymod/base.vmt", "materials/mymod/base tex.vtf", "materials/skybox/myskyup.vmt", "materials/skybox/mysky.vtf"] {
        assert!(r.shipped.contains(&p.to_owned()), "{p} not shipped: {:?}", r.shipped);
    }
    assert!(!r.shipped.iter().any(|p| p.starts_with("models/props/stock")), "stock files do not ship");
    assert!(!r.items.iter().any(|i| i.id == "missing_assets"), "{:?}", r.items.iter().map(|i| (&i.id, &i.files)).collect::<Vec<_>>());
    assert!(!r.items.iter().any(|i| i.id == "resolver_partial"));
}