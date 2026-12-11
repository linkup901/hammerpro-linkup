//! CSEET named compile presets over MCP: list, read, create or change, delete, use, assign per map, import and
//! export `.hpcpreset` files. Batch compiles (dispatch_batch, `--batch-compile`) take each map's preset.

use std::path::PathBuf;

use hp_app::AppState;
use hp_app::settings::compile_presets::{self as cp, NamedPreset};
use hp_app::settings::{CompilePresetSetting, CubemapBuildSetting, LightingSetting};
use hp_mcp::protocol::ToolResult;
use hp_ui_mapping::compile_presets as ui;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, MAX_NAME, R};

const MAX_ARGS: usize = cp::MAX_PRESET_ARGS;

domain! { "compile presets";
    list_compile_presets: Read, "List named compile presets",
        "Named compile presets beyond Draft/Normal/Final: the built-in \"Stock vbsp/vvis/vrad\", \"VRAD++\" and \
        \"Custom profile\" and the user's own. Each names a compiler (builtin, stock, vrad++, a compiler profile id \
        or name, or empty for the chosen one), a quality, the steps and their extra flags, HDR/LDR, cubemaps and \
        copy-to-game. Also gives the preset assigned to the open map and the one last used.",
        {}, [];
    get_compile_preset: Read, "Read a named compile preset",
        "One named compile preset, and the compiler it resolves to on this PC.",
        { "name": string("The preset's name.") }, ["name"];
    set_compile_preset: Edit, "Create or change a named compile preset",
        "Create a named compile preset, or change one (same name; a built-in one is replaced by yours until \
        delete_compile_preset). Fields left out keep their value (new presets: Normal quality, every step, HDR and \
        LDR, cubemaps auto, copy to the game). from_current: start from the current compile settings.",
        {
            "name": string("The preset's name (one line, at most 64 characters)."),
            "description": string("What it is for."),
            "compiler": string("builtin, stock (the game's Valve vbsp/vvis/vrad), vrad++ (a compiler profile that is VRAD++), a compiler profile id or name, or empty for the chosen one."),
            "quality": choice("Base quality.", &["draft", "normal", "final"]),
            "run_bsp": boolean("Run BSP."),
            "run_vis": boolean("Run VIS."),
            "run_rad": boolean("Run RAD."),
            "bsp_args": string("Extra BSP flags."),
            "vis_args": string("Extra VIS flags (external compilers; the built-in one runs visibility in its BSP step)."),
            "rad_args": string("Extra RAD flags."),
            "lighting": choice("LDR, HDR or both.", &["ldr", "hdr", "both"]),
            "cubemaps": choice("Build cubemaps after the compile.", &["auto", "on", "off"]),
            "copy_to_game": boolean("Copy the BSP into the game's maps folder."),
            "from_current": boolean("Start from the current compile settings (default false)."),
        }, ["name"];
    delete_compile_preset: Edit, "Delete a named compile preset",
        "Delete one of your named compile presets (a built-in one you changed comes back as it was).",
        { "name": string("The preset's name.") }, ["name"];
    apply_compile_preset: Edit, "Use a named compile preset",
        "Set the compile settings from a named compile preset (compiler, quality, steps, flags, HDR/LDR, cubemaps, \
        copy-to-game). The next compile_map uses them. Returns warnings, for example a compiler not found.",
        { "name": string("The preset's name.") }, ["name"];
    assign_compile_preset: Edit, "Assign a compile preset to a map",
        "Compile a map with a named preset: kept in the map's sidecar; File > Run, compile_map, the batch compile \
        and the compile workers use it. Empty name: no preset. Default map: the open one.",
        {
            "name": string("The preset's name, or empty to remove the assignment."),
            "map": string("A .vmf file (default: the open map)."),
        }, ["name"];
    export_compile_preset: Edit, "Export a compile preset file",
        "Save a named compile preset as a .hpcpreset file to share it.",
        {
            "name": string("The preset's name."),
            "path": string("Where to write the file (.hpcpreset)."),
        }, ["name", "path"];
    import_compile_preset: Edit, "Import a compile preset file",
        "Add the named compile preset of a .hpcpreset file (a preset with the same name is replaced).",
        { "path": string("The .hpcpreset file.") }, ["path"];
}

fn quality_id(q: CompilePresetSetting) -> &'static str {
    match q {
        CompilePresetSetting::Draft => "draft",
        CompilePresetSetting::Normal => "normal",
        CompilePresetSetting::Final => "final",
        CompilePresetSetting::Custom => "custom",
    }
}

fn lighting_id(l: LightingSetting) -> &'static str {
    match l {
        LightingSetting::Ldr => "ldr",
        LightingSetting::Hdr => "hdr",
        LightingSetting::Both => "both",
    }
}

fn preset_json(p: &NamedPreset) -> Value {
    json!({
        "name": p.name,
        "description": p.description,
        "builtin": cp::is_builtin(&p.name),
        "compiler": p.compiler,
        "quality": quality_id(p.quality),
        "run_bsp": p.run_bsp,
        "run_vis": p.run_vis,
        "run_rad": p.run_rad,
        "bsp_args": p.bsp_args,
        "vis_args": p.vis_args,
        "rad_args": p.rad_args,
        "lighting": lighting_id(p.lighting),
        "cubemaps": p.cubemaps.name(),
        "copy_to_game": p.copy_to_game,
        "summary": ui::summary(p),
    })
}

fn find(state: &AppState, name: &str) -> R<NamedPreset> {
    cp::find_preset(&cp::all_presets(&state.settings.compile.named_presets), name)
        .cloned()
        .ok_or_else(|| format!("no compile preset called {name} (list_compile_presets)"))
}

fn name_of<'a>(a: &'a Args<'_>) -> R<&'a str> {
    Ok(a.opt_str("name", MAX_NAME)?.ok_or("name is required")?.trim())
}

fn list_compile_presets(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let all = cp::all_presets(&state.settings.compile.named_presets);
    Ok(ToolResult::json(json!({
        "presets": all.iter().map(preset_json).collect::<Vec<_>>(),
        "assigned_to_map": ui::assigned(state),
        "last_used": Some(state.settings.compile.named_preset.clone()).filter(|n| !n.is_empty()),
        "file_extension": cp::PRESET_EXT,
    })))
}

fn get_compile_preset(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let p = find(state, name_of(a)?)?;
    let root = hp_ui_mapping::workers::batch_game(state).0;
    let detected = root.as_deref().map(hp_app::settings::compilers::detect_compilers).unwrap_or_default();
    let mut out = preset_json(&p);
    out["resolves_to"] = match ui::resolve_compiler(&p, &state.settings.compile, &detected) {
        Ok(Some(id)) => json!(id),
        Ok(None) => json!(state.settings.compile.active_compiler_id()),
        Err(e) => json!({ "error": e }),
    };
    Ok(ToolResult::json(out))
}

fn set_compile_preset(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let name = name_of(a)?.to_owned();
    let all = cp::all_presets(&state.settings.compile.named_presets);
    let mut p = if a.opt_bool("from_current")?.unwrap_or(false) {
        ui::from_settings(&state.settings.compile, &name)
    } else {
        cp::find_preset(&all, &name).cloned().unwrap_or_else(|| NamedPreset { name: name.clone(), ..NamedPreset::default() })
    };
    let text = |k: &str| a.opt_str(k, MAX_ARGS).map(|v| v.map(str::to_owned));
    if let Some(v) = text("description")? {
        p.description = v;
    }
    if let Some(v) = text("compiler")? {
        p.compiler = v.trim().to_owned();
    }
    if let Some(q) = a.opt_enum("quality", &["draft", "normal", "final"])? {
        p.quality = match q.as_str() {
            "draft" => CompilePresetSetting::Draft,
            "final" => CompilePresetSetting::Final,
            _ => CompilePresetSetting::Normal,
        };
    }
    for (k, slot) in [("run_bsp", &mut p.run_bsp), ("run_vis", &mut p.run_vis), ("run_rad", &mut p.run_rad), ("copy_to_game", &mut p.copy_to_game)] {
        if let Some(v) = a.opt_bool(k)? {
            *slot = v;
        }
    }
    if let Some(v) = text("bsp_args")? {
        p.bsp_args = v;
    }
    if let Some(v) = text("vis_args")? {
        p.vis_args = v;
    }
    if let Some(v) = text("rad_args")? {
        p.rad_args = v;
    }
    if let Some(l) = a.opt_enum("lighting", &["ldr", "hdr", "both"])? {
        p.lighting = match l.as_str() {
            "ldr" => LightingSetting::Ldr,
            "hdr" => LightingSetting::Hdr,
            _ => LightingSetting::Both,
        };
    }
    if let Some(c) = a.opt_enum("cubemaps", &["auto", "on", "off"])? {
        p.cubemaps = CubemapBuildSetting::parse(&c).unwrap_or_default();
    }
    p.name = name;
    cp::upsert(&mut state.settings.compile.named_presets, p.clone())?;
    state.settings_dirty = true;
    Ok(ToolResult::json(preset_json(&find(state, &p.name)?)))
}

fn delete_compile_preset(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let name = name_of(a)?;
    if !cp::remove(&mut state.settings.compile.named_presets, name) {
        return Err(if cp::is_builtin(name) {
            format!("{name} is built in and was not changed")
        } else {
            format!("no compile preset of yours called {name}")
        });
    }
    state.settings_dirty = true;
    Ok(ToolResult::json(json!({ "deleted": name, "builtin_back": cp::is_builtin(name) })))
}

fn apply_compile_preset(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let name = name_of(a)?.to_owned();
    let root = hp_ui_mapping::workers::batch_game(state).0;
    let warnings = ui::apply_by_name(&mut state.settings.compile, &name, root.as_deref())?;
    state.settings_dirty = true;
    let s = &state.settings.compile;
    Ok(ToolResult::json(json!({
        "applied": name,
        "warnings": warnings,
        "compiler": s.active_compiler_id(),
        "steps": { "bsp": s.run_bsp, "vis": s.run_vis, "rad": s.run_rad },
        "copy_to_game": s.copy_to_maps,
    })))
}

fn assign_compile_preset(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let name = a.opt_str("name", MAX_NAME)?.unwrap_or("").trim().to_owned();
    if !name.is_empty() {
        find(state, &name)?;
    }
    match a.opt_str("map", 4096)? {
        Some(map) => {
            let path = PathBuf::from(map);
            if !path.is_file() {
                return Err(format!("{} is not a file", path.display()));
            }
            ui::assign_to_file(&path, &name)?;
            Ok(ToolResult::json(json!({ "map": path.display().to_string(), "preset": name })))
        }
        None => {
            if state.doc.path().is_none() {
                return Err("the open map is not saved yet: save it first, or give map".into());
            }
            ui::assign(state, &name)?;
            Ok(ToolResult::json(json!({ "map": state.map_title(), "preset": name })))
        }
    }
}

fn export_compile_preset(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let p = find(state, name_of(a)?)?;
    let path = PathBuf::from(a.opt_str("path", 4096)?.ok_or("path is required")?);
    let path = if path.extension().is_none() { path.with_extension(cp::PRESET_EXT) } else { path };
    p.export(&path)?;
    Ok(ToolResult::json(json!({ "written": path.display().to_string() })))
}

fn import_compile_preset(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let path = PathBuf::from(a.opt_str("path", 4096)?.ok_or("path is required")?);
    let name = ui::import_file(state, &path)?;
    Ok(ToolResult::json(preset_json(&find(state, &name)?)))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    #[test]
    fn presets_are_made_used_shared_and_assigned() {
        let mut s = hp_app::testing::test_state();
        let list = ok(&mut s, "list_compile_presets", json!({}));
        let names: Vec<&str> = list["presets"].as_array().unwrap().iter().filter_map(|p| p["name"].as_str()).collect();
        assert!(names.contains(&"Stock vbsp/vvis/vrad") && names.contains(&"VRAD++") && names.contains(&"Custom profile"));
        let p = ok(
            &mut s,
            "set_compile_preset",
            json!({ "name": "Quick look", "compiler": "builtin", "quality": "draft", "run_vis": false, "rad_args": "-bounce 1", "lighting": "ldr", "cubemaps": "off", "copy_to_game": false }),
        );
        assert_eq!(p["quality"], "draft");
        let r = ok(&mut s, "apply_compile_preset", json!({ "name": "quick look" }));
        assert_eq!(r["steps"]["vis"], false);
        assert_eq!(s.settings.compile.extra_rad_args, "-bounce 1");
        assert!(!s.settings.compile.copy_to_maps);
        let dir = std::env::temp_dir().join(format!("hp_mcp_cpresets_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("quick");
        let w = ok(&mut s, "export_compile_preset", json!({ "name": "Quick look", "path": file.display().to_string() }));
        let written = w["written"].as_str().unwrap().to_owned();
        assert!(written.ends_with(".hpcpreset"));
        ok(&mut s, "delete_compile_preset", json!({ "name": "Quick look" }));
        err(&mut s, "apply_compile_preset", json!({ "name": "Quick look" }));
        ok(&mut s, "import_compile_preset", json!({ "path": written }));
        ok(&mut s, "get_compile_preset", json!({ "name": "Quick look" }));
        err(&mut s, "delete_compile_preset", json!({ "name": "VRAD++" }));
        err(&mut s, "assign_compile_preset", json!({ "name": "Quick look" }));
        let vmf = dir.join("some_map.vmf");
        std::fs::write(&vmf, "world { }").unwrap();
        ok(&mut s, "assign_compile_preset", json!({ "name": "Quick look", "map": vmf.display().to_string() }));
        assert_eq!(hp_app::settings::compile_presets::assigned_to(&vmf).as_deref(), Some("Quick look"));
        ok(&mut s, "assign_compile_preset", json!({ "name": "", "map": vmf.display().to_string() }));
        assert_eq!(hp_app::settings::compile_presets::assigned_to(&vmf), None);
        err(&mut s, "assign_compile_preset", json!({ "name": "missing", "map": vmf.display().to_string() }));
    }
}
