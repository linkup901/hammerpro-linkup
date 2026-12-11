//! CSEET: the "Auto (best for this PC)" lighting compiler. At compile time the graphics card of the PC that
//! compiles is detected and the lighting compiler is picked from a ranking the user can change:
//! - `profile`: a compiler profile marked `requires_gpu_vendor` (for example an external GPU lighting profile that
//!   requires an NVIDIA GPU) when this PC has that vendor's GPU and the profile's programs are found; a named
//!   compile preset that names the profile is applied as is (its steps, quality and options);
//! - `ray_traced`: Hammer Pro's built-in compiler with Ray Tracing, final quality, when a GPU usable by wgpu exists;
//! - `classic`: Hammer Pro's built-in compiler, classic radiosity, final quality (always possible).
//!
//! Nothing here depends on a game, a mod or a path of one PC. The choice logic is pure; the GPU is detected by
//! the caller (see `hp-ui-mapping`'s `compile::auto_light`).

use serde::{Deserialize, Serialize};

use super::compile_presets::NamedPreset;
use super::compilers::CompilerProfile;

/// The compiler id (and preset compiler key) of the automatic choice.
pub const AUTO_COMPILER: &str = "auto";
/// Test override of the detected GPU vendor: `amd`, `intel`, `nvidia` or `none`.
pub const FAKE_GPU_ENV: &str = "HAMMERPRO_FAKE_GPU_VENDOR";
pub const VENDOR_NVIDIA: u32 = 0x10DE;
pub const VENDOR_AMD: u32 = 0x1002;
pub const VENDOR_INTEL: u32 = 0x8086;

pub fn is_auto_id(id: &str) -> bool {
    let id = id.trim();
    id.eq_ignore_ascii_case(AUTO_COMPILER) || id.eq_ignore_ascii_case("auto (best for this pc)")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Other(u32),
}

impl GpuVendor {
    pub fn from_id(id: u32) -> GpuVendor {
        match id {
            VENDOR_NVIDIA => GpuVendor::Nvidia,
            VENDOR_AMD => GpuVendor::Amd,
            VENDOR_INTEL => GpuVendor::Intel,
            other => GpuVendor::Other(other),
        }
    }

    /// The key a profile's `requires_gpu_vendor` uses.
    pub fn key(self) -> String {
        match self {
            GpuVendor::Nvidia => "nvidia".into(),
            GpuVendor::Amd => "amd".into(),
            GpuVendor::Intel => "intel".into(),
            GpuVendor::Other(id) => format!("0x{id:04x}"),
        }
    }

    pub fn label(self) -> String {
        match self {
            GpuVendor::Nvidia => "NVIDIA".into(),
            GpuVendor::Amd => "AMD".into(),
            GpuVendor::Intel => "Intel".into(),
            GpuVendor::Other(id) => format!("vendor 0x{id:04X}"),
        }
    }

    /// Whether a `requires_gpu_vendor` value names this vendor ("nvidia", "amd", "intel" or a hex vendor id).
    pub fn matches(self, wanted: &str) -> bool {
        let w = wanted.trim().to_ascii_lowercase();
        if w.is_empty() {
            return false;
        }
        if let Some(hex) = w.strip_prefix("0x") {
            return u32::from_str_radix(hex, 16).is_ok_and(|id| GpuVendor::from_id(id) == self);
        }
        w == self.key()
    }
}

/// The graphics card found on the PC that compiles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuReport {
    /// `None`: no GPU usable by wgpu.
    pub vendor: Option<GpuVendor>,
    pub name: String,
    /// Set by the `HAMMERPRO_FAKE_GPU_VENDOR` test override.
    pub faked: bool,
}

impl GpuReport {
    pub fn none() -> GpuReport {
        GpuReport { vendor: None, name: String::new(), faked: false }
    }

    pub fn of(vendor: GpuVendor, name: &str) -> GpuReport {
        GpuReport { vendor: Some(vendor), name: name.to_owned(), faked: false }
    }

    /// The test override value parsed; `Err` for an unknown value.
    pub fn from_fake(value: &str) -> Result<GpuReport, String> {
        let v = value.trim().to_ascii_lowercase();
        let vendor = match v.as_str() {
            "nvidia" => Some(GpuVendor::Nvidia),
            "amd" => Some(GpuVendor::Amd),
            "intel" => Some(GpuVendor::Intel),
            "none" => None,
            _ => return Err(format!("{FAKE_GPU_ENV}={value}: use amd, intel, nvidia or none")),
        };
        let name = vendor.map_or_else(String::new, |g| format!("{} (faked)", g.label()));
        Ok(GpuReport { vendor, name, faked: true })
    }

    /// The test override from the environment, when set and valid.
    pub fn from_env() -> Option<GpuReport> {
        let v = std::env::var(FAKE_GPU_ENV).ok().filter(|v| !v.trim().is_empty())?;
        match GpuReport::from_fake(&v) {
            Ok(r) => Some(r),
            Err(e) => {
                log::warn!("{e}");
                None
            }
        }
    }

    pub fn describe(&self) -> String {
        let fake = if self.faked { format!(" [{FAKE_GPU_ENV}]") } else { String::new() };
        match self.vendor {
            Some(v) if self.name.trim().is_empty() => format!("{}{fake}", v.label()),
            Some(v) => format!("{} ({}){fake}", self.name.trim(), v.label()),
            None => format!("no GPU usable by wgpu{fake}"),
        }
    }
}

/// One choice of the ranking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoOption {
    /// A compiler profile marked `requires_gpu_vendor` for this PC's GPU (with its named preset, if any).
    Profile,
    /// Hammer Pro ray traced, final quality.
    RayTraced,
    /// Hammer Pro classic, final quality.
    Classic,
}

impl AutoOption {
    pub const ALL: [AutoOption; 3] = [AutoOption::Profile, AutoOption::RayTraced, AutoOption::Classic];

    pub fn key(self) -> &'static str {
        match self {
            AutoOption::Profile => "profile",
            AutoOption::RayTraced => "ray_traced",
            AutoOption::Classic => "classic",
        }
    }

    pub fn parse(text: &str) -> Option<AutoOption> {
        let t = text.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        match t.as_str() {
            "profile" | "gpu_profile" | "vendor_profile" => Some(AutoOption::Profile),
            "ray_traced" | "raytraced" | "raytracing" | "rt" => Some(AutoOption::RayTraced),
            "classic" | "radiosity" => Some(AutoOption::Classic),
            _ => None,
        }
    }
}

/// The user's ranking: missing options are added in the default order; classic is always possible, so the
/// options after it are never reached.
pub fn normalized_order(order: &[AutoOption]) -> Vec<AutoOption> {
    let mut out: Vec<AutoOption> = Vec::with_capacity(3);
    for o in order.iter().chain(AutoOption::ALL.iter()) {
        if !out.contains(o) {
            out.push(*o);
        }
    }
    out
}

pub fn default_order() -> Vec<AutoOption> {
    AutoOption::ALL.to_vec()
}

/// Parses a ranking such as "profile, ray_traced, classic".
pub fn parse_order(text: &str) -> Result<Vec<AutoOption>, String> {
    let mut out = Vec::new();
    for word in text.split([',', ' ', ';', '>']).filter(|w| !w.trim().is_empty()) {
        let o = AutoOption::parse(word).ok_or_else(|| format!("unknown choice {word}: profile, ray_traced or classic"))?;
        if !out.contains(&o) {
            out.push(o);
        }
    }
    if out.is_empty() {
        return Err("give at least one of profile, ray_traced, classic".to_owned());
    }
    Ok(normalized_order(&out))
}

pub fn order_text(order: &[AutoOption]) -> String {
    normalized_order(order).iter().map(|o| o.key()).collect::<Vec<_>>().join(", ")
}

/// What Auto picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoPick {
    /// A vendor profile; `preset` is the named compile preset that names it (applied as is), if any.
    Profile { id: String, name: String, preset: Option<String> },
    RayTraced,
    Classic,
}

impl AutoPick {
    pub fn option(&self) -> AutoOption {
        match self {
            AutoPick::Profile { .. } => AutoOption::Profile,
            AutoPick::RayTraced => AutoOption::RayTraced,
            AutoPick::Classic => AutoOption::Classic,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            AutoPick::Profile { name, preset: Some(p), .. } => format!("{name} (preset \"{p}\")"),
            AutoPick::Profile { name, .. } => name.clone(),
            AutoPick::RayTraced => "Hammer Pro ray traced, final quality".to_owned(),
            AutoPick::Classic => "Hammer Pro classic, final quality".to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoDecision {
    pub gpu: GpuReport,
    pub pick: AutoPick,
    /// Why, in plain English (one line per option considered).
    pub reasons: Vec<String>,
}

impl AutoDecision {
    pub fn reason(&self) -> String {
        self.reasons.join("; ")
    }

    /// The compile log line.
    pub fn log_line(&self) -> String {
        format!("Lighting Auto: GPU found: {}. Choice: {}. Reason: {}.", self.gpu.describe(), self.pick.describe(), self.reason())
    }
}

/// The profiles marked for a GPU vendor.
pub fn vendor_profiles(profiles: &[CompilerProfile]) -> impl Iterator<Item = &CompilerProfile> {
    profiles.iter().filter(|p| !p.requires_gpu_vendor.trim().is_empty())
}

/// Picks the lighting compiler. `programs_found` says whether every program a profile runs exists on this PC.
pub fn choose(
    gpu: &GpuReport,
    profiles: &[CompilerProfile],
    presets: &[NamedPreset],
    order: &[AutoOption],
    programs_found: &dyn Fn(&CompilerProfile) -> bool,
) -> AutoDecision {
    let mut reasons = Vec::new();
    for option in normalized_order(order) {
        match option {
            AutoOption::Profile => {
                let marked: Vec<&CompilerProfile> = vendor_profiles(profiles).collect();
                let Some(vendor) = gpu.vendor else {
                    if !marked.is_empty() {
                        reasons.push("GPU profiles skipped: no GPU".to_owned());
                    }
                    continue;
                };
                if marked.is_empty() {
                    reasons.push("no compiler profile is marked requires_gpu_vendor".to_owned());
                    continue;
                }
                let for_vendor: Vec<&CompilerProfile> =
                    marked.iter().copied().filter(|p| vendor.matches(&p.requires_gpu_vendor)).collect();
                if for_vendor.is_empty() {
                    let wants: Vec<String> =
                        marked.iter().map(|p| format!("{} requires {}", p.name, p.requires_gpu_vendor.trim())).collect();
                    reasons.push(format!("{} (this GPU is {})", wants.join(", "), vendor.label()));
                    continue;
                }
                let mut found = None;
                for p in for_vendor {
                    if programs_found(p) {
                        found = Some(p);
                        break;
                    }
                    reasons.push(format!("{}: a program it runs was not found", p.name));
                }
                let Some(p) = found else { continue };
                let preset = presets
                    .iter()
                    .find(|pr| {
                        let k = pr.compiler.trim();
                        k.eq_ignore_ascii_case(&p.id) || k.eq_ignore_ascii_case(p.name.trim())
                    })
                    .map(|pr| pr.name.clone());
                reasons.push(format!(
                    "{} GPU and the profile {} requires {} with its programs found",
                    vendor.label(),
                    p.name,
                    p.requires_gpu_vendor.trim()
                ));
                return AutoDecision {
                    gpu: gpu.clone(),
                    pick: AutoPick::Profile { id: p.id.clone(), name: p.name.clone(), preset },
                    reasons,
                };
            }
            AutoOption::RayTraced => {
                if gpu.vendor.is_some() {
                    reasons.push("a GPU usable by wgpu traces the lighting".to_owned());
                    return AutoDecision { gpu: gpu.clone(), pick: AutoPick::RayTraced, reasons };
                }
                reasons.push("ray traced skipped: no GPU usable by wgpu".to_owned());
            }
            AutoOption::Classic => {
                reasons.push(if gpu.vendor.is_some() {
                    "classic is ranked before the GPU choices".to_owned()
                } else {
                    "classic radiosity runs on the processor".to_owned()
                });
                return AutoDecision { gpu: gpu.clone(), pick: AutoPick::Classic, reasons };
            }
        }
    }
    AutoDecision { gpu: gpu.clone(), pick: AutoPick::Classic, reasons }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nv_profile() -> CompilerProfile {
        CompilerProfile {
            id: "user:gpu".into(),
            requires_gpu_vendor: "nvidia".into(),
            ..CompilerProfile::blank("External GPU lighting")
        }
    }

    fn preset() -> NamedPreset {
        NamedPreset { name: "GPU preset".into(), compiler: "user:gpu".into(), ..NamedPreset::default() }
    }

    fn pick(vendor: &str, found: bool) -> AutoDecision {
        let gpu = GpuReport::from_fake(vendor).expect("fake");
        choose(&gpu, &[nv_profile()], &[preset()], &default_order(), &|_| found)
    }

    #[test]
    fn nvidia_with_the_profile_picks_the_profile_and_its_preset() {
        let d = pick("nvidia", true);
        assert_eq!(
            d.pick,
            AutoPick::Profile { id: "user:gpu".into(), name: "External GPU lighting".into(), preset: Some("GPU preset".into()) }
        );
        assert!(d.log_line().contains("GPU found: NVIDIA") && d.log_line().contains("requires nvidia"));
    }

    #[test]
    fn nvidia_without_the_programs_falls_back_to_ray_traced() {
        let d = pick("nvidia", false);
        assert_eq!(d.pick, AutoPick::RayTraced);
        assert!(d.reason().contains("not found"));
    }

    #[test]
    fn nvidia_without_a_marked_profile_is_ray_traced() {
        let gpu = GpuReport::from_fake("nvidia").unwrap();
        let d = choose(&gpu, &[CompilerProfile::blank("x")], &[], &default_order(), &|_| true);
        assert_eq!(d.pick, AutoPick::RayTraced);
    }

    #[test]
    fn amd_and_intel_pick_ray_traced() {
        for v in ["amd", "intel"] {
            let d = pick(v, true);
            assert_eq!(d.pick, AutoPick::RayTraced, "{v}");
            assert!(d.reason().contains("requires nvidia"), "{v}: {}", d.reason());
        }
    }

    #[test]
    fn no_gpu_picks_classic() {
        let d = pick("none", true);
        assert_eq!(d.pick, AutoPick::Classic);
        assert!(d.log_line().contains("no GPU usable by wgpu"));
    }

    #[test]
    fn the_ranking_is_followed() {
        let gpu = GpuReport::from_fake("nvidia").unwrap();
        let order = [AutoOption::RayTraced, AutoOption::Profile];
        assert_eq!(choose(&gpu, &[nv_profile()], &[], &order, &|_| true).pick, AutoPick::RayTraced);
        let order = [AutoOption::Classic];
        assert_eq!(choose(&gpu, &[nv_profile()], &[], &order, &|_| true).pick, AutoPick::Classic);
        let none = GpuReport::from_fake("none").unwrap();
        assert_eq!(choose(&none, &[nv_profile()], &[], &[AutoOption::RayTraced], &|_| true).pick, AutoPick::Classic);
    }

    #[test]
    fn rankings_parse_and_fill_in() {
        assert_eq!(parse_order("ray_traced").unwrap(), vec![AutoOption::RayTraced, AutoOption::Profile, AutoOption::Classic]);
        assert_eq!(order_text(&parse_order("classic > profile").unwrap()), "classic, profile, ray_traced");
        assert!(parse_order("vrad").is_err() && parse_order("").is_err());
    }

    #[test]
    fn vendors_and_fakes() {
        assert_eq!(GpuVendor::from_id(0x10DE), GpuVendor::Nvidia);
        assert_eq!(GpuVendor::from_id(0x1002), GpuVendor::Amd);
        assert_eq!(GpuVendor::from_id(0x8086), GpuVendor::Intel);
        assert!(GpuVendor::Nvidia.matches("NVIDIA") && GpuVendor::Nvidia.matches("0x10de") && !GpuVendor::Amd.matches("nvidia"));
        assert!(GpuReport::from_fake("matrox").is_err());
        assert!(GpuReport::from_fake("none").unwrap().vendor.is_none());
        assert!(is_auto_id("Auto") && !is_auto_id("builtin"));
    }

    #[test]
    fn a_profile_without_the_field_reads_and_writes_as_before() {
        let p: CompilerProfile = toml::from_str("id = \"user:1\"\nname = \"x\"\n").expect("toml");
        assert!(p.requires_gpu_vendor.is_empty());
        assert!(!toml::to_string(&p).unwrap().contains("requires_gpu_vendor"));
        let q: CompilerProfile = toml::from_str("id = \"user:1\"\nname = \"x\"\nrequires_gpu_vendor = \"nvidia\"\n").unwrap();
        assert_eq!(q.requires_gpu_vendor, "nvidia");
    }
}
