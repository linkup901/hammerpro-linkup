//! CSEET: the lighting compiler "Auto (best for this PC)" at compile time. The GPU of the PC that compiles is
//! detected (the wgpu adapter the ray tracer would use, or the `HAMMERPRO_FAKE_GPU_VENDOR` test override), the
//! choice is made by `hp_app::settings::lighting_auto::choose` and applied to a copy of the compile settings:
//! a vendor profile with its named preset (its steps exactly), Hammer Pro ray traced or Hammer Pro classic,
//! both final quality. The user's own setting stays "auto".

use std::path::Path;

use hp_app::settings::compile_presets as cp;
use hp_app::settings::compilers::{self, CompilerProfile, CompilerStepKind};
use hp_app::settings::lighting_auto::{self as la, AutoDecision, AutoPick, GpuReport, GpuVendor};
use hp_app::settings::{CompilePresetSetting, CompileSettings, RayQualitySetting};
use hp_compile::ToolPaths;
use hp_compile::template::{Tokens, expand, expand_args};

/// The GPU of this PC: the test override when set, else the wgpu adapter the ray tracer would trace on.
pub fn detect_gpu() -> GpuReport {
    if let Some(r) = GpuReport::from_env() {
        return r;
    }
    match hp_raytrace::detect_adapter() {
        Some((id, name)) => GpuReport::of(GpuVendor::from_id(id), &name),
        None => GpuReport::none(),
    }
}

fn tools_for(s: &CompileSettings, root: Option<&Path>) -> Option<ToolPaths> {
    let root = root.map(Path::to_path_buf).or_else(hp_fs::detect_gmod_root)?;
    super::tools::resolve(&root, s).ok().map(|r| r.tools)
}

const SCRIPT_EXTS: [&str; 6] = [".py", ".ps1", ".exe", ".bat", ".cmd", ".com"];

/// Whether every program a profile runs exists on this PC: each enabled step's program (an absolute path or a
/// name on PATH) and the absolute script or program paths in its arguments.
pub fn programs_found(p: &CompilerProfile, tools: Option<&ToolPaths>) -> bool {
    let tokens = tools.map(|t| super::compilers::tokens(p, Path::new("map.vmf"), t)).unwrap_or_else(Tokens::default);
    let steps = p.steps.iter().filter(|s| s.enabled && s.kind.runs_program() && s.kind != CompilerStepKind::Game);
    for st in steps {
        let exe = expand(st.exe.trim(), &tokens);
        if exe.trim().is_empty() || super::compilers::find_program(&exe).is_none() {
            return false;
        }
        for a in expand_args(&st.args, &tokens) {
            let a = a.trim().trim_matches('"');
            let low = a.to_ascii_lowercase();
            let path = Path::new(a);
            if path.is_absolute() && SCRIPT_EXTS.iter().any(|e| low.ends_with(e)) && !path.is_file() {
                return false;
            }
        }
    }
    true
}

/// What Auto would pick on this PC with these settings.
pub fn decide(s: &CompileSettings, root: Option<&Path>) -> AutoDecision {
    decide_with(s, &detect_gpu(), root)
}

pub fn decide_with(s: &CompileSettings, gpu: &GpuReport, root: Option<&Path>) -> AutoDecision {
    let tools = tools_for(s, root);
    let detected = tools.as_ref().map(|t| compilers::detect_compilers(&t.game_dir)).unwrap_or_default();
    let all = compilers::all_compilers(&s.compilers, &detected);
    let presets = cp::all_presets(&s.named_presets);
    la::choose(gpu, &all, &presets, &s.lighting_auto_order, &|p| programs_found(p, tools.as_ref()))
}

/// Applies a decision to compile settings (a copy used for one compile). Returns warnings.
pub fn apply(s: &mut CompileSettings, d: &AutoDecision, root: Option<&Path>) -> Vec<String> {
    let mut warnings = Vec::new();
    match &d.pick {
        AutoPick::Profile { id, preset, .. } => {
            if let Some(name) = preset {
                let game_dir = tools_for(s, root).map(|t| t.game_dir);
                match super::presets::apply_by_name(s, name, game_dir.as_deref()) {
                    Ok(w) => warnings.extend(w),
                    Err(e) => warnings.push(e),
                }
            } else {
                super::plan::apply_preset(s, CompilePresetSetting::Final);
            }
            if !s.active_compiler_id().eq_ignore_ascii_case(id) {
                s.set_active_compiler(id);
            }
        }
        AutoPick::RayTraced | AutoPick::Classic => {
            s.set_active_compiler(compilers::BUILTIN_COMPILER);
            super::plan::apply_preset(s, CompilePresetSetting::Final);
            s.raytracing.on = d.pick == AutoPick::RayTraced;
            if s.raytracing.on {
                s.raytracing.quality = RayQualitySetting::Final;
            }
        }
    }
    warnings
}

/// Before a compile: when the lighting compiler is Auto, picks and applies the choice. Returns the decision and
/// the warnings of applying it (`None`: the compiler is not Auto).
pub fn resolve(s: &mut CompileSettings, root: Option<&Path>) -> Option<(AutoDecision, Vec<String>)> {
    resolve_with(s, &detect_gpu(), root)
}

pub fn resolve_with(s: &mut CompileSettings, gpu: &GpuReport, root: Option<&Path>) -> Option<(AutoDecision, Vec<String>)> {
    if !s.uses_auto_compiler() {
        return None;
    }
    let d = decide_with(s, gpu, root);
    let w = apply(s, &d, root);
    Some((d, w))
}

/// The JSON of `get_lighting_auto` (MCP).
pub fn report_json(s: &CompileSettings, root: Option<&Path>) -> serde_json::Value {
    let d = decide(s, root);
    let marked: Vec<serde_json::Value> = la::vendor_profiles(&s.compilers)
        .map(|p| serde_json::json!({ "id": p.id, "name": p.name, "requires_gpu_vendor": p.requires_gpu_vendor }))
        .collect();
    serde_json::json!({
        "active": s.uses_auto_compiler(),
        "gpu": {
            "found": d.gpu.vendor.is_some(),
            "vendor": d.gpu.vendor.map(|v| v.key()),
            "name": d.gpu.name,
            "faked": d.gpu.faked,
            "describe": d.gpu.describe(),
        },
        "choice": d.pick.option().key(),
        "choice_text": d.pick.describe(),
        "profile": match &d.pick { AutoPick::Profile { id, .. } => serde_json::Value::from(id.clone()), _ => serde_json::Value::Null },
        "preset": match &d.pick { AutoPick::Profile { preset: Some(p), .. } => serde_json::Value::from(p.clone()), _ => serde_json::Value::Null },
        "reason": d.reason(),
        "log_line": d.log_line(),
        "order": la::normalized_order(&s.lighting_auto_order).iter().map(|o| o.key()).collect::<Vec<_>>(),
        "vendor_profiles": marked,
        "fake_env": la::FAKE_GPU_ENV,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hp_app::settings::NamedPreset;
    use hp_app::settings::lighting_auto::AutoOption;

    fn settings() -> CompileSettings {
        let mut s = CompileSettings::default();
        let mut p = CompilerProfile::blank("GPU lighting");
        p.id = "user:gpu".into();
        p.requires_gpu_vendor = "nvidia".into();
        // cmd / sh is on PATH on every test machine.
        let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
        for st in &mut p.steps {
            st.exe = shell.into();
            st.args = "$path".into();
        }
        s.compilers.push(p);
        s.named_presets.push(NamedPreset {
            name: "GPU preset".into(),
            compiler: "user:gpu".into(),
            quality: CompilePresetSetting::Final,
            copy_to_game: false,
            ..NamedPreset::default()
        });
        s.set_active_compiler(la::AUTO_COMPILER);
        s
    }

    fn run(vendor: &str) -> (CompileSettings, AutoDecision) {
        let mut s = settings();
        let gpu = GpuReport::from_fake(vendor).unwrap();
        let (d, w) = resolve_with(&mut s, &gpu, None).expect("auto");
        assert!(w.is_empty(), "{w:?}");
        (s, d)
    }

    #[test]
    fn nvidia_applies_the_vendor_preset() {
        let (s, d) = run("nvidia");
        assert_eq!(d.pick.option(), AutoOption::Profile);
        assert_eq!(s.active_compiler_id(), "user:gpu");
        assert_eq!(s.named_preset, "GPU preset");
        assert!(!s.copy_to_maps && s.preset == CompilePresetSetting::Final);
        assert!(!s.uses_auto_compiler());
    }

    #[test]
    fn amd_and_intel_get_ray_traced_final() {
        for v in ["amd", "intel"] {
            let (s, d) = run(v);
            assert_eq!(d.pick, AutoPick::RayTraced, "{v}");
            assert!(s.uses_builtin_compiler() && s.raytracing.on && s.raytracing.quality == RayQualitySetting::Final);
            assert_eq!(s.preset, CompilePresetSetting::Final);
        }
    }

    #[test]
    fn no_gpu_gets_classic_final() {
        let (s, d) = run("none");
        assert_eq!(d.pick, AutoPick::Classic);
        assert!(s.uses_builtin_compiler() && !s.raytracing.on && s.preset == CompilePresetSetting::Final);
    }

    #[test]
    fn a_missing_program_skips_the_profile() {
        let mut s = settings();
        s.compilers[0].steps[0].exe = "Z:/no/such/compiler.exe".into();
        let (d, _) = resolve_with(&mut s, &GpuReport::from_fake("nvidia").unwrap(), None).unwrap();
        assert_eq!(d.pick, AutoPick::RayTraced);
        assert!(d.reason().contains("not found"));
    }

    #[test]
    fn a_missing_script_skips_the_profile() {
        let mut s = settings();
        let missing = if cfg!(windows) { r"Z:\no\such\bake.py" } else { "/no/such/bake.py" };
        s.compilers[0].steps[0].args = format!("-B \"{missing}\" $path");
        let d = decide_with(&s, &GpuReport::from_fake("nvidia").unwrap(), None);
        assert_eq!(d.pick, AutoPick::RayTraced);
    }

    #[test]
    fn other_compilers_are_left_alone() {
        let mut s = settings();
        s.set_active_compiler("builtin");
        assert!(resolve_with(&mut s, &GpuReport::from_fake("nvidia").unwrap(), None).is_none());
    }

    #[test]
    fn the_report_says_what_and_why() {
        let s = settings();
        let j = report_json(&s, None);
        assert_eq!(j["active"], true);
        assert!(j["reason"].as_str().is_some_and(|r| !r.is_empty()));
        assert_eq!(j["order"][0], "profile");
    }
}
