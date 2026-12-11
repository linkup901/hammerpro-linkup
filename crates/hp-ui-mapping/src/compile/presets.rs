//! CSEET: named compile presets in the compile window and in compiles: resolving a preset's compiler (built-in,
//! stock Valve tools, VRAD++ or a compiler profile), applying it to the compile settings, the per-map assignment
//! (kept in the map's sidecar) used by File > Run, the parallel batch compile and the compile workers.

use std::path::{Path, PathBuf};

use egui::{RichText, Ui};
use hp_app::settings::compile_presets::{
    self as cp, COMPILER_BUILTIN, COMPILER_STOCK, COMPILER_VRADPP, MapCompilePreset, NamedPreset,
};
use hp_app::settings::compilers::{self, CompilerProfile, CompilerStepKind};
use hp_app::settings::{CompileSettings, CubemapBuildSetting, LightingSetting};
use hp_app::{AppState, Severity, t, tf};

use super::plan;

/// Whether a compiler profile is VRAD++ (its name, or the program of its RAD step).
pub fn is_vradpp(p: &CompilerProfile) -> bool {
    let norm = |s: &str| s.to_ascii_lowercase().replace([' ', '_', '-'], "");
    let hit = |s: &str| {
        let n = norm(s);
        n.contains("vrad++") || n.contains("vradpp") || n.contains("vradplusplus")
    };
    hit(&p.name)
        || p.step(CompilerStepKind::Rad).is_some_and(|st| {
            Path::new(&st.exe).file_stem().is_some_and(|f| hit(&f.to_string_lossy())) || hit(&st.exe)
        })
}

/// The compiler id a preset asks for: `None` keeps the chosen one.
pub fn resolve_compiler(
    p: &NamedPreset,
    s: &CompileSettings,
    detected: &[CompilerProfile],
) -> Result<Option<String>, String> {
    let key = p.compiler.trim();
    if key.is_empty() {
        return Ok(None);
    }
    if key.eq_ignore_ascii_case(COMPILER_BUILTIN) {
        return Ok(Some(compilers::BUILTIN_COMPILER.to_owned()));
    }
    if hp_app::settings::lighting_auto::is_auto_id(key) {
        return Ok(Some(hp_app::settings::lighting_auto::AUTO_COMPILER.to_owned()));
    }
    let all = compilers::all_compilers(&s.compilers, detected);
    if key.eq_ignore_ascii_case(COMPILER_STOCK) {
        let stock = all.iter().find(|c| {
            c.is_detected()
                && ["detected:valve:", "detected:sdk:"].iter().any(|pre| c.id.to_ascii_lowercase().starts_with(pre))
        });
        return stock.map(|c| Some(c.id.clone())).ok_or_else(|| t!("cpresets.err_no_stock").to_owned());
    }
    if key.eq_ignore_ascii_case(COMPILER_VRADPP) {
        return all.iter().find(|c| is_vradpp(c)).map(|c| Some(c.id.clone())).ok_or_else(|| t!("cpresets.err_no_vradpp").to_owned());
    }
    compilers::find_compiler(&all, key).map(|c| Some(c.id.clone())).ok_or_else(|| tf!("cpresets.err_no_compiler", key))
}

/// Applies a named preset to compile settings. Returns warnings (a compiler that was not found keeps the chosen
/// one; VIS flags do nothing with the built-in compiler, which runs visibility inside its BSP step).
pub fn apply_named(s: &mut CompileSettings, p: &NamedPreset, detected: &[CompilerProfile]) -> Vec<String> {
    let mut warnings = Vec::new();
    plan::apply_preset(s, p.quality);
    s.run_bsp = p.run_bsp;
    s.run_vis = p.run_vis;
    s.run_rad = p.run_rad;
    s.lighting = p.lighting;
    s.build_cubemaps = p.cubemaps;
    s.copy_to_maps = p.copy_to_game;
    match resolve_compiler(p, s, detected) {
        Ok(Some(id)) => s.set_active_compiler(&id),
        Ok(None) => {}
        Err(e) => warnings.push(e),
    }
    s.preset_step_args.clear();
    for (k, v) in [("bsp", &p.bsp_args), ("vis", &p.vis_args), ("rad", &p.rad_args)] {
        if !v.trim().is_empty() {
            s.preset_step_args.insert(k.to_owned(), v.trim().to_owned());
        }
    }
    if s.uses_builtin_compiler() {
        s.extra_bsp_args = p.bsp_args.trim().to_owned();
        s.extra_rad_args = p.rad_args.trim().to_owned();
        if !p.vis_args.trim().is_empty() {
            warnings.push(t!("cpresets.warn_vis_builtin").to_owned());
        }
    }
    s.named_preset = p.name.clone();
    warnings
}

/// The flags a named preset adds to an external compiler's step.
pub(crate) fn step_args(s: &CompileSettings, kind: CompilerStepKind) -> Option<&str> {
    let key = match kind {
        CompilerStepKind::Bsp => "bsp",
        CompilerStepKind::Vis => "vis",
        CompilerStepKind::Rad => "rad",
        _ => return None,
    };
    s.preset_step_args.get(key).map(String::as_str).filter(|a| !a.trim().is_empty())
}

/// Applies the preset called `name` (built-in or stored) to `s`, detecting compilers in `game_dir`.
pub fn apply_by_name(s: &mut CompileSettings, name: &str, game_dir: Option<&Path>) -> Result<Vec<String>, String> {
    let all = cp::all_presets(&s.named_presets);
    let p = cp::find_preset(&all, name).cloned().ok_or_else(|| tf!("cpresets.err_unknown", name))?;
    let detected = game_dir.map(compilers::detect_compilers).unwrap_or_default();
    Ok(apply_named(s, &p, &detected))
}

/// The preset assigned to the open map (its sidecar).
pub fn assigned(state: &AppState) -> Option<String> {
    Some(state.sidecar.get::<MapCompilePreset>().name).filter(|n| !n.trim().is_empty())
}

/// Assigns a preset to the open map (empty: none).
pub fn assign(state: &mut AppState, name: &str) -> Result<(), String> {
    let name = name.trim();
    if !name.is_empty() && cp::find_preset(&cp::all_presets(&state.settings.compile.named_presets), name).is_none() {
        return Err(tf!("cpresets.err_unknown", name));
    }
    state.sidecar.set(&MapCompilePreset { name: name.to_owned() });
    Ok(())
}

/// Assigns a preset to a map that is not open (its sidecar in the default folder).
pub fn assign_to_file(vmf: &Path, name: &str) -> Result<(), String> {
    let dir = hp_app::sidecar::Sidecar::default_dir();
    let mut sc = hp_app::sidecar::Sidecar::open(Some(dir.as_path()), Some(vmf));
    sc.set(&MapCompilePreset { name: name.trim().to_owned() });
    sc.flush().map(|_| ()).map_err(|e| e.to_string())
}

/// Before a compile of the open map: its assigned preset is applied (once per change).
pub fn apply_assigned(state: &mut AppState) {
    let Some(name) = assigned(state) else { return };
    if state.settings.compile.named_preset.eq_ignore_ascii_case(&name) {
        return;
    }
    let root = super::game_root(state);
    match apply_by_name(&mut state.settings.compile, &name, root.as_deref()) {
        Ok(warnings) => {
            state.settings_dirty = true;
            state.notify(Severity::Info, tf!("cpresets.applied_map", name));
            for w in warnings {
                state.notify(Severity::Warning, w);
            }
        }
        Err(e) => state.notify(Severity::Warning, e),
    }
}

/// One map of a batch: its preset is the one given, else the one assigned to it.
pub fn batch_job(vmf: PathBuf, preset: hp_app::settings::CompilePresetSetting, named: Option<&str>) -> super::BatchJob {
    let named = named.map(str::to_owned).filter(|n| !n.trim().is_empty()).or_else(|| cp::assigned_to(&vmf));
    super::BatchJob { vmf, preset, named }
}

fn lighting_text(l: LightingSetting) -> &'static str {
    match l {
        LightingSetting::Ldr => t!("compile.lighting.ldr"),
        LightingSetting::Hdr => t!("compile.lighting.hdr"),
        LightingSetting::Both => t!("compile.lighting.both"),
    }
}

/// A one-line summary of a preset.
pub fn summary(p: &NamedPreset) -> String {
    let compiler = if p.compiler.trim().is_empty() { t!("cpresets.compiler_chosen").to_owned() } else { p.compiler.clone() };
    let steps: Vec<&str> = [(p.run_bsp, "BSP"), (p.run_vis, "VIS"), (p.run_rad, "RAD")]
        .into_iter()
        .filter_map(|(on, n)| on.then_some(n))
        .collect();
    let cubemaps = match p.cubemaps {
        CubemapBuildSetting::Auto => t!("cpresets.cubemaps_auto"),
        CubemapBuildSetting::On => t!("cpresets.cubemaps_on"),
        CubemapBuildSetting::Off => t!("cpresets.cubemaps_off"),
    };
    format!(
        "{compiler} · {:?} · {} · {} · {cubemaps}{}",
        p.quality,
        steps.join("+"),
        lighting_text(p.lighting),
        if p.copy_to_game { format!(" · {}", t!("cpresets.copy")) } else { String::new() }
    )
}

/// The compile window's row: pick a named preset, apply it, assign it to this map, save the current settings as
/// a preset, import and export preset files.
pub(crate) fn named_row(ui: &mut Ui, state: &mut AppState, detected: &[CompilerProfile]) {
    let all = cp::all_presets(&state.settings.compile.named_presets);
    let id = egui::Id::unique("hp_cpresets_pick");
    let mut pick: String = ui
        .ctx()
        .data(|d| d.get_temp::<String>(id))
        .filter(|n| cp::find_preset(&all, n).is_some())
        .or_else(|| assigned(state))
        .or_else(|| Some(state.settings.compile.named_preset.clone()).filter(|n| !n.is_empty()))
        .unwrap_or_else(|| all.first().map(|p| p.name.clone()).unwrap_or_default());
    let mut msg: Option<(Severity, String)> = None;
    ui.horizontal_wrapped(|ui| {
        egui::ComboBox::from_id_salt("hp_cpresets_combo").selected_text(pick.clone()).width(140.0).show_ui(ui, |ui| {
            for p in &all {
                ui.selectable_value(&mut pick, p.name.clone(), &p.name).on_hover_text(summary(p));
            }
        });
        let chosen = cp::find_preset(&all, &pick).cloned();
        if ui.button(t!("cpresets.apply")).on_hover_text(t!("cpresets.apply_tip")).clicked()
            && let Some(p) = &chosen
        {
            for w in apply_named(&mut state.settings.compile, p, detected) {
                msg = Some((Severity::Warning, w));
            }
            state.settings_dirty = true;
        }
        let here = assigned(state);
        let is_here = here.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(&pick));
        if ui
            .add_enabled(state.doc.path().is_some(), egui::Button::selectable(is_here, t!("cpresets.assign")))
            .on_hover_text(t!("cpresets.assign_tip"))
            .clicked()
        {
            let r = if is_here { assign(state, "") } else { assign(state, &pick) };
            if let Err(e) = r {
                msg = Some((Severity::Warning, e));
            }
        }
        if ui.button(t!("cpresets.save_as")).on_hover_text(t!("cpresets.save_as_tip")).clicked() {
            let name = tf!("cpresets.new_name", state.settings.compile.named_presets.len() + 1);
            let p = from_settings(&state.settings.compile, &name);
            match cp::upsert(&mut state.settings.compile.named_presets, p) {
                Ok(()) => {
                    pick = name;
                    state.settings_dirty = true;
                }
                Err(e) => msg = Some((Severity::Warning, e)),
            }
        }
        if ui.button(t!("cpresets.import")).on_hover_text(t!("cpresets.import_tip")).clicked()
            && let Some(path) = rfd_pick(false, &pick)
        {
            match import_file(state, &path) {
                Ok(name) => pick = name,
                Err(e) => msg = Some((Severity::Warning, e)),
            }
        }
        if ui.button(t!("cpresets.export")).on_hover_text(t!("cpresets.export_tip")).clicked()
            && let Some(p) = &chosen
            && let Some(path) = rfd_pick(true, &p.name)
            && let Err(e) = p.export(&path)
        {
            msg = Some((Severity::Warning, e));
        }
        if let Some(p) = &chosen
            && !cp::is_builtin(&p.name)
            && ui.button(t!("cpresets.delete")).clicked()
            && cp::remove(&mut state.settings.compile.named_presets, &p.name)
        {
            state.settings_dirty = true;
        }
    });
    if let Some(p) = cp::find_preset(&all, &pick) {
        ui.add(egui::Label::new(RichText::new(summary(p)).weak().small()).wrap());
    }
    if let Some(h) = assigned(state) {
        ui.add(egui::Label::new(RichText::new(tf!("cpresets.assigned_note", h)).small()).wrap());
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, pick));
    if let Some((sev, m)) = msg {
        state.notify(sev, m);
    }
}

fn rfd_pick(save: bool, name: &str) -> Option<PathBuf> {
    let d = rfd::FileDialog::new().add_filter(t!("cpresets.file_kind"), &[cp::PRESET_EXT]);
    if save {
        let file: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        d.set_file_name(format!("{file}.{}", cp::PRESET_EXT)).save_file()
    } else {
        d.pick_file()
    }
}

/// A preset holding the current compile settings.
pub fn from_settings(s: &CompileSettings, name: &str) -> NamedPreset {
    let arg = |k: &str| s.preset_step_args.get(k).cloned().unwrap_or_default();
    let builtin = s.uses_builtin_compiler();
    NamedPreset {
        name: name.to_owned(),
        description: String::new(),
        compiler: if builtin { COMPILER_BUILTIN.to_owned() } else { s.active_compiler_id().to_owned() },
        quality: s.preset,
        run_bsp: s.run_bsp,
        run_vis: s.run_vis,
        run_rad: s.run_rad,
        bsp_args: if builtin { s.extra_bsp_args.clone() } else { arg("bsp") },
        vis_args: arg("vis"),
        rad_args: if builtin { s.extra_rad_args.clone() } else { arg("rad") },
        lighting: s.lighting,
        cubemaps: s.build_cubemaps,
        copy_to_game: s.copy_to_maps,
    }
}

/// Imports a preset file into the stored presets (a preset of the same name is replaced). Returns its name.
pub fn import_file(state: &mut AppState, path: &Path) -> Result<String, String> {
    let p = NamedPreset::import(path)?;
    let name = p.name.clone();
    cp::upsert(&mut state.settings.compile.named_presets, p)?;
    state.settings_dirty = true;
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hp_app::settings::CompilePresetSetting;
    use hp_app::settings::compilers::CompilerStep;

    fn profile(id: &str, name: &str, rad: &str) -> CompilerProfile {
        let mut p = CompilerProfile::blank(name);
        p.id = id.into();
        if let Some(st) = p.steps.iter_mut().find(|s| s.kind == CompilerStepKind::Rad) {
            *st = CompilerStep { exe: rad.into(), ..st.clone() };
        }
        p
    }

    #[test]
    fn compilers_resolve_by_key() {
        crate::register_translations();
        let detected = vec![profile("detected:valve:bin", "Valve (bin)", r"C:\game\bin\vrad.exe")];
        let mut s = CompileSettings::default();
        s.compilers.push(profile("user:1", "Fast tools", r"C:\tools\vrad_pp.exe"));
        let p = |c: &str| NamedPreset { name: "x".into(), compiler: c.into(), ..NamedPreset::default() };
        assert_eq!(resolve_compiler(&p(""), &s, &detected), Ok(None));
        assert_eq!(resolve_compiler(&p("builtin"), &s, &detected), Ok(Some("builtin".into())));
        assert_eq!(resolve_compiler(&p("stock"), &s, &detected), Ok(Some("detected:valve:bin".into())));
        assert_eq!(resolve_compiler(&p("vrad++"), &s, &detected), Ok(Some("user:1".into())));
        assert_eq!(resolve_compiler(&p("fast tools"), &s, &detected), Ok(Some("user:1".into())));
        assert!(resolve_compiler(&p("nope"), &s, &detected).is_err());
        assert!(resolve_compiler(&p("stock"), &s, &[]).is_err());
    }

    #[test]
    fn applying_sets_steps_flags_lighting_cubemaps_and_copy() {
        crate::register_translations();
        let mut s = CompileSettings::default();
        let p = NamedPreset {
            name: "Iterate".into(),
            compiler: "builtin".into(),
            quality: CompilePresetSetting::Draft,
            run_vis: false,
            bsp_args: "-nodetail".into(),
            vis_args: "-fast".into(),
            rad_args: "-bounce 2".into(),
            lighting: LightingSetting::Hdr,
            cubemaps: CubemapBuildSetting::Off,
            copy_to_game: false,
            ..NamedPreset::default()
        };
        let w = apply_named(&mut s, &p, &[]);
        assert_eq!(w.len(), 1, "VIS flags with the built-in compiler: {w:?}");
        assert_eq!(s.preset, CompilePresetSetting::Draft);
        assert!(!s.run_vis && s.run_bsp && s.run_rad);
        assert_eq!((s.extra_bsp_args.as_str(), s.extra_rad_args.as_str()), ("-nodetail", "-bounce 2"));
        assert_eq!(s.lighting, LightingSetting::Hdr);
        assert_eq!(s.build_cubemaps, CubemapBuildSetting::Off);
        assert!(!s.copy_to_maps);
        assert_eq!(s.named_preset, "Iterate");
        assert_eq!(step_args(&s, CompilerStepKind::Vis), Some("-fast"));
        let back = from_settings(&s, "Iterate");
        assert_eq!((back.quality, back.run_vis, back.bsp_args.as_str()), (CompilePresetSetting::Draft, false, "-nodetail"));
        // A user compiler profile: its steps get the flags.
        s.compilers.push(profile("user:4", "Mine", "vrad.exe"));
        let ext = NamedPreset { name: "Ext".into(), compiler: "user:4".into(), rad_args: "-final".into(), ..NamedPreset::default() };
        assert!(apply_named(&mut s, &ext, &[]).is_empty());
        assert_eq!(s.active_compiler_id(), "user:4");
        assert_eq!(step_args(&s, CompilerStepKind::Rad), Some("-final"));
        match super::super::compilers::choice_with(&s, &[]) {
            super::super::compilers::Choice::External(p) => {
                assert!(p.step(CompilerStepKind::Rad).unwrap().extra.contains("-final"));
            }
            other => panic!("{other:?}"),
        }
        assert!(apply_by_name(&mut s, "missing", None).is_err());
        assert!(apply_by_name(&mut s, "Custom profile", None).unwrap().is_empty());
    }

    #[test]
    fn batch_jobs_take_the_given_or_assigned_preset() {
        let dir = crate::test_scratch("cpresets_batch");
        let vmf = dir.join("assigned_map.vmf");
        std::fs::write(&vmf, "world { }").unwrap();
        let j = batch_job(vmf.clone(), CompilePresetSetting::Normal, Some("VRAD++"));
        assert_eq!(j.named.as_deref(), Some("VRAD++"));
        let j = batch_job(dir.join("never_assigned_map_xyz.vmf"), CompilePresetSetting::Normal, None);
        assert_eq!(j.named, None);
    }
}
