//! The built-in Workshop rule table (rules.json, researched 2026-12-13, with source URLs).

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Source {
    pub url: String,
    pub says: String,
    pub confirmed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub format: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub app_id: u32,
    pub install_folder: String,
    pub stock_vpks: Vec<String>,
    pub stock_fgds: Vec<String>,
    /// folder_or_vpk, vpk, gma, bsp or unsupported.
    pub format: String,
    #[serde(default)]
    pub packed_by_uploader: bool,
    pub metadata_file: Option<String>,
    pub allowed_ext: Vec<String>,
    #[serde(default)]
    pub use_gma_whitelist: bool,
    pub blocked_ext: Vec<String>,
    pub size_limit_mb: Option<u64>,
    pub size_note: String,
    pub thumbnail: Thumbnail,
    pub loads: BTreeMap<String, String>,
    pub mount_modes: Vec<String>,
    pub uploader: String,
    pub bsp_versions: Vec<i32>,
    pub sprp_versions: Vec<u16>,
    pub notes: Vec<String>,
    pub sources: Vec<Source>,
}

impl Target {
    /// Whether a file with this virtual path may ship in an addon of this target.
    pub fn allows(&self, vpath: &str) -> bool {
        let ext = vpath.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if self.blocked_ext.iter().any(|b| *b == ext) {
            return false;
        }
        if self.use_gma_whitelist {
            return hp_gma::whitelist::is_allowed(&vpath.to_ascii_lowercase());
        }
        self.allowed_ext.iter().any(|a| *a == ext)
    }

    pub fn loads(&self, what: &str) -> &str {
        self.loads.get(what).map_or("unconfirmed", String::as_str)
    }

    pub fn supported(&self) -> bool {
        self.format != "unsupported"
    }
}

#[derive(Debug, Deserialize)]
struct Table {
    researched: String,
    targets: Vec<Target>,
}

static RULES_JSON: &str = include_str!("rules.json");

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(RULES_JSON).expect("built-in rules.json parses"))
}

pub fn rules() -> &'static [Target] {
    &table().targets
}

pub fn researched() -> &'static str {
    &table().researched
}

pub fn target(id: &str) -> Option<&'static Target> {
    rules().iter().find(|t| t.id.eq_ignore_ascii_case(id))
}

/// Finds the target game's install folder in the Steam libraries listed by `libraries`.
pub fn find_install(t: &Target, libraries: &[std::path::PathBuf]) -> Option<std::path::PathBuf> {
    libraries.iter().map(|l| l.join("steamapps").join("common").join(&t.install_folder)).find(|p| p.is_dir())
}