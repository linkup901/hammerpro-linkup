//! CSEET: named compile presets beyond Draft / Normal / Final. A preset names a compiler (the built-in one, the
//! stock Valve vbsp/vvis/vrad, VRAD++ or any compiler profile), a quality, which steps run with which extra
//! flags, HDR/LDR, cubemaps and copy-to-game. Presets are kept in settings.toml, shared as `.hpcpreset` files
//! and assigned per map (in the map's sidecar); batch compiles and compile workers use each map's preset.
//! Nothing here depends on a game or a mod.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::compile::{CompilePresetSetting, CubemapBuildSetting, LightingSetting};
use crate::sidecar::SidecarSection;

/// Extension of a shared preset file.
pub const PRESET_EXT: &str = "hpcpreset";
pub const MAX_PRESETS: usize = 64;
pub const MAX_PRESET_NAME: usize = 64;
pub const MAX_PRESET_ARGS: usize = 2048;
/// Compiler keys a preset can name besides a compiler profile id or name.
pub const COMPILER_BUILTIN: &str = "builtin";
pub const COMPILER_STOCK: &str = "stock";
pub const COMPILER_VRADPP: &str = "vrad++";
/// CSEET: "Auto (best for this PC)": the lighting compiler is picked from the GPU of the PC that compiles.
pub const COMPILER_AUTO: &str = super::lighting_auto::AUTO_COMPILER;
const FILE_FORMAT: i64 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NamedPreset {
    pub name: String,
    pub description: String,
    /// "builtin", "stock" (Valve vbsp/vvis/vrad found next to the game), "vrad++", "auto" (best for this PC),
    /// a compiler profile id or
    /// name, or empty to keep the compiler chosen in the compile window.
    pub compiler: String,
    pub quality: CompilePresetSetting,
    pub run_bsp: bool,
    pub run_vis: bool,
    pub run_rad: bool,
    pub bsp_args: String,
    pub vis_args: String,
    pub rad_args: String,
    pub lighting: LightingSetting,
    pub cubemaps: CubemapBuildSetting,
    pub copy_to_game: bool,
}

impl Default for NamedPreset {
    fn default() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            compiler: String::new(),
            quality: CompilePresetSetting::Normal,
            run_bsp: true,
            run_vis: true,
            run_rad: true,
            bsp_args: String::new(),
            vis_args: String::new(),
            rad_args: String::new(),
            lighting: LightingSetting::Both,
            cubemaps: CubemapBuildSetting::Auto,
            copy_to_game: true,
        }
    }
}

/// The presets every install has (a stored preset with the same name replaces one).
pub fn builtin_presets() -> Vec<NamedPreset> {
    vec![
        NamedPreset {
            name: "Stock vbsp/vvis/vrad".into(),
            description: "The game's own Valve compilers, normal quality, HDR and LDR".into(),
            compiler: COMPILER_STOCK.into(),
            ..NamedPreset::default()
        },
        NamedPreset {
            name: "VRAD++".into(),
            description: "VRAD++ (a compiler profile whose name or VRAD program is VRAD++), final quality, cubemaps".into(),
            compiler: COMPILER_VRADPP.into(),
            quality: CompilePresetSetting::Final,
            cubemaps: CubemapBuildSetting::On,
            ..NamedPreset::default()
        },
        NamedPreset {
            name: "Auto (best for this PC)".into(),
            description: "The lighting compiler picked from the GPU of the PC that compiles: a compiler profile marked for this GPU's vendor (with its own preset), else Hammer Pro ray traced, else Hammer Pro classic; final quality".into(),
            compiler: COMPILER_AUTO.into(),
            quality: CompilePresetSetting::Final,
            ..NamedPreset::default()
        },
        NamedPreset {
            name: "Custom profile".into(),
            description: "The compiler profile chosen in the compile window, with this preset's steps and flags".into(),
            ..NamedPreset::default()
        },
    ]
}

pub fn is_builtin(name: &str) -> bool {
    builtin_presets().iter().any(|p| p.name.eq_ignore_ascii_case(name.trim()))
}

/// Built-in presets (unless replaced) then the stored ones.
pub fn all_presets(stored: &[NamedPreset]) -> Vec<NamedPreset> {
    let mut out: Vec<NamedPreset> = builtin_presets()
        .into_iter()
        .map(|b| stored.iter().find(|s| s.name.eq_ignore_ascii_case(&b.name)).cloned().unwrap_or(b))
        .collect();
    out.extend(stored.iter().filter(|s| !is_builtin(&s.name)).cloned());
    out
}

pub fn find_preset<'a>(list: &'a [NamedPreset], name: &str) -> Option<&'a NamedPreset> {
    list.iter().find(|p| p.name.eq_ignore_ascii_case(name.trim()))
}

fn check_args(what: &str, text: &str) -> Result<(), String> {
    if text.len() > MAX_PRESET_ARGS {
        return Err(format!("{what} is longer than {MAX_PRESET_ARGS} characters"));
    }
    if text.contains(['\n', '\r', '\0']) {
        return Err(format!("{what} must be one line"));
    }
    Ok(())
}

impl NamedPreset {
    /// Trims the name and refuses what a compile could not use.
    pub fn validate(&mut self) -> Result<(), String> {
        self.name = self.name.trim().to_owned();
        if self.name.is_empty() {
            return Err("a preset needs a name".into());
        }
        if self.name.chars().count() > MAX_PRESET_NAME || self.name.contains(['\n', '\r', '\0']) {
            return Err(format!("the name must be one line of at most {MAX_PRESET_NAME} characters"));
        }
        check_args("the description", &self.description)?;
        check_args("the compiler", &self.compiler)?;
        check_args("the BSP flags", &self.bsp_args)?;
        check_args("the VIS flags", &self.vis_args)?;
        check_args("the RAD flags", &self.rad_args)?;
        if !(self.run_bsp || self.run_vis || self.run_rad) {
            return Err("the preset runs no step".into());
        }
        Ok(())
    }

    /// The text of a shared preset file.
    pub fn to_file_text(&self) -> String {
        #[derive(Serialize)]
        struct File<'a> {
            format: i64,
            compile_preset: &'a NamedPreset,
        }
        let body = toml::to_string(&File { format: FILE_FORMAT, compile_preset: self }).unwrap_or_default();
        format!("# Hammer Pro compile preset\n{body}")
    }

    pub fn from_file_text(text: &str) -> Result<NamedPreset, String> {
        #[derive(Deserialize)]
        struct File {
            format: Option<i64>,
            compile_preset: NamedPreset,
        }
        let f: File = toml::from_str(text).map_err(|e| format!("not a compile preset file: {e}"))?;
        if f.format.is_some_and(|v| v > FILE_FORMAT) {
            return Err("the preset was made by a newer Hammer Pro".into());
        }
        let mut p = f.compile_preset;
        p.validate()?;
        Ok(p)
    }

    pub fn export(&self, path: &Path) -> Result<(), String> {
        std::fs::write(path, self.to_file_text()).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn import(path: &Path) -> Result<NamedPreset, String> {
        let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.len() > 256 * 1024 {
            return Err(format!("{}: too big for a compile preset", path.display()));
        }
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_file_text(&text)
    }
}

/// Adds or replaces (same name) a stored preset.
pub fn upsert(stored: &mut Vec<NamedPreset>, mut p: NamedPreset) -> Result<(), String> {
    p.validate()?;
    let full = stored.len() >= MAX_PRESETS;
    match stored.iter_mut().find(|s| s.name.eq_ignore_ascii_case(&p.name)) {
        Some(s) => *s = p,
        None if full => return Err(format!("at most {MAX_PRESETS} presets")),
        None => stored.push(p),
    }
    Ok(())
}

/// Removes a stored preset (a built-in one comes back as it was).
pub fn remove(stored: &mut Vec<NamedPreset>, name: &str) -> bool {
    let before = stored.len();
    stored.retain(|s| !s.name.eq_ignore_ascii_case(name.trim()));
    stored.len() != before
}

/// The preset assigned to one map (its sidecar's `compile_preset` section); empty: none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapCompilePreset {
    pub name: String,
}

impl SidecarSection for MapCompilePreset {
    const NAME: &'static str = "compile_preset";
}

/// The preset assigned to the map at `vmf` (read from its sidecar in the default sidecar folder).
pub fn assigned_to(vmf: &Path) -> Option<String> {
    let dir = crate::sidecar::Sidecar::default_dir();
    let sc = crate::sidecar::Sidecar::open(Some(dir.as_path()), Some(vmf));
    Some(sc.get::<MapCompilePreset>().name).filter(|n| !n.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_round_trip_through_files() {
        let p = NamedPreset {
            name: "  Fast iterate ".into(),
            compiler: "user:2".into(),
            quality: CompilePresetSetting::Draft,
            run_vis: false,
            bsp_args: "-nodetail".into(),
            rad_args: "-bounce 2".into(),
            lighting: LightingSetting::Ldr,
            cubemaps: CubemapBuildSetting::Off,
            copy_to_game: false,
            ..NamedPreset::default()
        };
        let text = p.to_file_text();
        let back = NamedPreset::from_file_text(&text).unwrap();
        assert_eq!(back.name, "Fast iterate");
        assert_eq!(NamedPreset { name: p.name.trim().into(), ..p.clone() }, back);
        let dir = std::env::temp_dir().join(format!("hp_presets_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join(format!("x.{PRESET_EXT}"));
        back.export(&f).unwrap();
        assert_eq!(NamedPreset::import(&f).unwrap(), back);
        assert!(NamedPreset::from_file_text("format = 9\n[compile_preset]\nname = \"a\"").is_err());
        assert!(NamedPreset::from_file_text("[compile_preset]\nname = \"\"").is_err());
        assert!(NamedPreset::from_file_text("[compile_preset]\nname = \"a\"\nrad_args = \"x\\ny\"").is_err());
        assert!(NamedPreset::from_file_text("hello").is_err());
    }

    #[test]
    fn builtins_can_be_replaced_and_come_back() {
        let mut stored = Vec::new();
        let all = all_presets(&stored);
        assert_eq!(all.len(), 4);
        assert!(find_preset(&all, "vrad++").is_some_and(|p| p.compiler == COMPILER_VRADPP));
        let mine = NamedPreset { name: "VRAD++".into(), rad_args: "-final".into(), ..NamedPreset::default() };
        upsert(&mut stored, mine).unwrap();
        upsert(&mut stored, NamedPreset { name: "Mine".into(), ..NamedPreset::default() }).unwrap();
        let all = all_presets(&stored);
        assert_eq!(all.len(), 5);
        assert_eq!(find_preset(&all, "vrad++").unwrap().rad_args, "-final");
        assert!(remove(&mut stored, "vrad++"));
        assert_eq!(find_preset(&all_presets(&stored), "VRAD++").unwrap().rad_args, "");
        assert!(upsert(&mut stored, NamedPreset { name: "x".into(), run_bsp: false, run_vis: false, run_rad: false, ..NamedPreset::default() }).is_err());
    }
}
