//! The Workshop audit: checks a mod (chosen maps or the whole campaign) against a target's rules and builds a
//! report with a recommended release shape. Read only: it never writes into the mod folder.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::rules::{self, Source, Target};
use crate::closure::{self, LeftOutFn};
use crate::scan::{self, MapNeeds};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Blocker,
    Warning,
    Info,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    /// Applied only in the staging copy by apply_fixes.
    Auto { fix: String },
    /// Something only the user can do.
    User { steps: Vec<String> },
    /// A choice the user makes (clickable).
    Decision { question: String, choices: Vec<String>, default: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub check: String,
    pub map: Option<String>,
    pub severity: Severity,
    pub title: String,
    pub why: String,
    pub count: usize,
    pub files: Vec<String>,
    pub action: Action,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    WorkshopOnly,
    WorkshopLitePlusFullMod,
    FullModOnly,
}

impl Shape {
    pub fn id(self) -> &'static str {
        match self {
            Shape::WorkshopOnly => "workshop_only",
            Shape::WorkshopLitePlusFullMod => "workshop_lite_plus_full_mod",
            Shape::FullModOnly => "full_mod_only",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MapSummary {
    pub map: String,
    pub bsp_version: Option<i32>,
    pub sprp_version: Option<u16>,
    pub bsp_bytes: u64,
    pub packed_files: usize,
    pub custom_entities: Vec<String>,
    pub custom_shaders: Vec<String>,
    pub changelevels: Vec<String>,
    pub needs_code: bool,
    pub needed_files: usize,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub target: String,
    pub target_name: String,
    pub mod_dir: String,
    pub game_install: Option<String>,
    pub prefix: String,
    pub scope: String,
    pub maps: Vec<MapSummary>,
    pub items: Vec<Item>,
    pub shape: Shape,
    pub shape_why: String,
    pub shipped_files: usize,
    pub shipped_bytes: u64,
    pub unused_files: usize,
    pub unused_bytes: u64,
    pub size_limit_mb: Option<u64>,
    pub stock_checked: bool,
    pub fgd_checked: bool,
    pub rules_researched: String,
    pub sources: Vec<Source>,
    pub generated_unix: u64,
    /// Virtual paths that ship (used by apply_fixes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shipped: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unused: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bsp_referenced: Vec<String>,
    /// Files unticked in Map assets that no audited map still needs: never copied to the staging copy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
    /// What the audit would tick or untick in Map assets, each with its reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ticks: Vec<Tick>,
}

/// A suggestion for the Map assets tick list ("pack only ticked entries"): the user confirms there what ships.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tick {
    pub file: String,
    /// true = tick it (ship), false = untick it (leave out).
    pub ship: bool,
    pub reason: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AuditOptions {
    pub target: String,
    pub mod_dir: PathBuf,
    /// Chosen maps; empty means the whole campaign (every map in maps/ minus `exclude`).
    pub maps: Vec<String>,
    pub prefix: Option<String>,
    pub game_install: Option<PathBuf>,
    pub steam_libraries: Vec<PathBuf>,
    pub exclude: Vec<String>,
}

pub const DEFAULT_EXCLUDE: &[&str] = &["*_review*", "*_rv_*", "sst_*", "*_test*", "*_cheapbase*", "*_backup*"];

/// Shaders shipped with stock Source 1 singleplayer games (SDK 2013 stdshaders); anything else needs a shader DLL.
pub const STOCK_SHADERS: &[&str] = &[
    "lightmappedgeneric", "vertexlitgeneric", "unlitgeneric", "worldvertextransition", "water", "refract", "sky",
    "eyes", "eyerefract", "teeth", "cable", "spritecard", "sprite", "monitorscreen", "modulate", "decalmodulate",
    "unlittwotexture", "lightmappedtwotexture", "windowimposter", "wireframe", "core", "patch", "subrect",
    "lightmappedreflective", "splinecard", "particlesphere", "shadow", "shadowbuild", "depthwrite", "engine_post",
    "screenspace_general", "black", "white", "lightmappedgeneric_decal", "worldtwotextureblend", "decalbasetimeslightmapalphablendselfillum",
    "jellyfish", "aftershock", "motion_blur", "bloom", "blurfilterx", "blurfiltery", "downsample", "accumbuff4sample",
    "lightshafts", "unlitgeneric_dx6", "vortwarp", "teeth", "flesh", "portalrefract", "skyfog", "volumeclouds",
];

fn stock_shader(name: &str) -> bool {
    let n = name.trim_matches('"').to_ascii_lowercase();
    let n = n.trim_end_matches("_dx9").trim_end_matches("_dx8").trim_end_matches("_hdr").trim_end_matches("_dx6");
    STOCK_SHADERS.contains(&n)
}

/// Classes the compilers and engine use that FGDs do not list.
const ENGINE_CLASSES: &[&str] = &["worldspawn", "info_overlay_accessor", "info_lighting", "func_areaportalwindow",
    "infodecal", "info_node", "info_hint"];

/// Prefix suggestion: the leading token most map names share (bs2_autumn_m1 -> bs2).
pub fn suggest_prefix(maps: &[String]) -> String {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for m in maps {
        if let Some(t) = m.split('_').next().filter(|t| !t.is_empty() && *t != m) {
            *counts.entry(t.to_ascii_lowercase()).or_default() += 1;
        }
    }
    counts.into_iter().max_by_key(|(_, c)| *c).map_or_else(|| "mymod".to_owned(), |(t, _)| t)
}

/// Whether a content path carries the prefix in a folder name or the file name (materials/bs2_x/..., bs2_y.mdl).
pub fn has_prefix(vpath: &str, prefix: &str) -> bool {
    let p = prefix.to_ascii_lowercase();
    vpath.split('/').skip(1).any(|seg| seg.starts_with(&p))
}

fn glob(pattern: &str, text: &str) -> bool {
    hp_gma::whitelist::wildcard_match(&pattern.to_ascii_lowercase(), &text.to_ascii_lowercase())
}

/// Stock file index of the target game (paths from its VPKs).
pub fn stock_index(t: &Target, install: &Path) -> HashSet<String> {
    let mut out = HashSet::new();
    for v in &t.stock_vpks {
        if let Ok(a) = hp_vpk::VpkArchive::open(install.join(v)) {
            for (p, _) in a.iter() {
                out.insert(scan::norm(p));
            }
        }
    }
    out
}

fn fgd_classes(paths: &[PathBuf], include: &[PathBuf]) -> BTreeSet<String> {
    let Ok(fgd) = hp_fgd::Fgd::load_with_include_dirs(paths, include) else { return BTreeSet::new() };
    fgd.classes.iter().filter(|c| !c.kind.is_base()).map(|c| c.name.to_ascii_lowercase()).collect()
}

pub fn default_steam_libraries() -> Vec<PathBuf> {
    let mut libs: Vec<PathBuf> = Vec::new();
    for root in [r"C:\Program Files (x86)\Steam", r"E:\Program Files (x86)\Steam", r"D:\Program Files (x86)\Steam"] {
        let root = PathBuf::from(root);
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = std::fs::read_to_string(&vdf) {
            let toks = scan::tokens(&text);
            for w in toks.windows(2) {
                if w[0].eq_ignore_ascii_case("path") {
                    libs.push(PathBuf::from(w[1].replace("\\\\", "\\")));
                }
            }
        }
        if root.is_dir() {
            libs.push(root);
        }
    }
    libs.sort();
    libs.dedup();
    libs
}
fn item(id: &str, check: &str, map: Option<&str>, severity: Severity, title: String, why: String, files: Vec<String>, action: Action) -> Item {
    let count = files.len();
    let mut files = files;
    files.truncate(200);
    Item { id: id.to_owned(), check: check.to_owned(), map: map.map(str::to_owned), severity, title, why, count, files, action }
}

fn auto(fix: &str) -> Action {
    Action::Auto { fix: fix.to_owned() }
}

fn user(steps: &[&str]) -> Action {
    Action::User { steps: steps.iter().map(|s| (*s).to_owned()).collect() }
}

fn decision(question: &str, choices: &[&str], default: &str) -> Action {
    Action::Decision {
        question: question.to_owned(),
        choices: choices.iter().map(|s| (*s).to_owned()).collect(),
        default: default.to_owned(),
    }
}

pub fn run_audit(opts: &AuditOptions) -> Result<Report, String> {
    run_audit_with(opts, &closure::nothing_left_out)
}

/// The audit with the Map assets ticks: `left_out(map, graph)` names the files the user unticked for that map.
pub fn run_audit_with(opts: &AuditOptions, left_out: LeftOutFn<'_>) -> Result<Report, String> {
    let t = rules::target(&opts.target).ok_or_else(|| format!("unknown Workshop target {:?}", opts.target))?;
    if !opts.mod_dir.is_dir() {
        return Err(format!("the mod folder {} does not exist", opts.mod_dir.display()));
    }
    let libs = if opts.steam_libraries.is_empty() { default_steam_libraries() } else { opts.steam_libraries.clone() };
    let install = opts.game_install.clone().filter(|p| p.is_dir()).or_else(|| rules::find_install(t, &libs));
    let scan = scan::scan_mod(&opts.mod_dir);
    let all_maps = scan.maps();
    let exclude: Vec<String> =
        if opts.exclude.is_empty() { DEFAULT_EXCLUDE.iter().map(|s| (*s).to_owned()).collect() } else { opts.exclude.clone() };
    let (maps, scope) = if opts.maps.is_empty() {
        (all_maps.iter().filter(|m| !exclude.iter().any(|p| glob(p, m))).cloned().collect::<Vec<_>>(), "campaign".to_owned())
    } else {
        (opts.maps.iter().map(|m| m.trim_end_matches(".bsp").to_ascii_lowercase()).collect(), "maps".to_owned())
    };
    let prefix = opts.prefix.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| suggest_prefix(&all_maps)).to_ascii_lowercase();
    let stock = install.as_ref().map(|i| stock_index(t, i)).unwrap_or_default();
    let stock_fgd = install
        .as_ref()
        .map(|i| {
            let paths: Vec<PathBuf> = t.stock_fgds.iter().map(|f| i.join(f)).filter(|p| p.is_file()).collect();
            fgd_classes(&paths, &[i.join("bin")])
        })
        .unwrap_or_default();
    let mod_fgd = fgd_classes(&scan.fgds, &[opts.mod_dir.join("fgd")]);
    let sounds = scan::soundscripts(&scan);
    let resolver = closure::Resolver::new(&scan, t, install.as_deref());

    let mut items: Vec<Item> = Vec::new();
    if !t.supported() {
        items.push(item("target_unsupported", "target", None, Severity::Blocker, format!("{} cannot take Source 1 content", t.name),
            t.size_note.clone(), Vec::new(), user(&["Pick another Workshop target, or release the full mod."])));
    }
    if install.is_none() {
        items.push(item("stock_unchecked", "stock", None, Severity::Warning, format!("{} is not installed: stock files and FGD were not checked", t.name),
            "Override and entity checks need the target game's VPKs and FGD on this PC.".to_owned(), Vec::new(),
            user(&["Install the target game or give its folder (game_install), then run the audit again."])));
    }
    if let Some(e) = &resolver.error {
        items.push(item("resolver_partial", "stock", None, Severity::Warning, format!("Not every content source could be opened ({e})"),
            "The dependency resolver mounts the mod folder, the mod's VPKs and the target's stock VPKs; what could not be opened was not followed.".to_owned(),
            Vec::new(), user(&["Check the mod's VPKs and the target game's VPKs, then run the audit again."])));
    }

    // Per map.
    let mut summaries = Vec::new();
    let mut needs: Vec<MapNeeds> = Vec::new();
    for m in &maps {
        let n = scan::map_needs(&scan, m, &sounds, &resolver, left_out);
        let mut s = MapSummary { map: m.clone(), error: n.error.clone(), ..Default::default() };
        if let Some(b) = &n.bsp {
            s.bsp_version = Some(b.version);
            s.sprp_version = b.sprp_version;
            s.bsp_bytes = b.size;
            s.packed_files = b.packed.len();
            if !t.bsp_versions.is_empty() && !t.bsp_versions.contains(&b.version) {
                items.push(item("bsp_version", "bsp", Some(m), Severity::Blocker, format!("{m}: BSP version {} is not one {} loads", b.version, t.name),
                    format!("{} loads BSP versions {:?}.", t.name, t.bsp_versions), vec![format!("maps/{m}.bsp")],
                    user(&["Compile the map with the target game's compilers."])));
            }
            if let Some(v) = b.sprp_version {
                if !t.sprp_versions.is_empty() && !t.sprp_versions.contains(&v) {
                    items.push(item("sprp_version", "bsp", Some(m), Severity::Blocker, format!("{m}: static prop lump v{v} is not loaded by {}", t.name),
                        format!("{} reads static prop lump versions {:?}.", t.name, t.sprp_versions), vec![format!("maps/{m}.bsp")],
                        user(&["Recompile with compilers that write a supported static prop version."])));
                }
            }
            if b.compressed_lumps {
                items.push(item("compressed_lumps", "bsp", Some(m), Severity::Warning, format!("{m}: compressed lumps (not fully checked)"),
                    "LZMA compressed lumps were skipped by the audit.".to_owned(), Vec::new(), user(&["Check this map by hand in the clean game."])));
            }
            let packed_over: Vec<String> = b.packed.iter().map(|(p, _)| p.clone()).filter(|p| stock.contains(p)).collect();
            if !packed_over.is_empty() {
                items.push(item("packed_override", "overrides", Some(m), Severity::Warning,
                    format!("{m}: {} packed files replace stock files while the map runs", packed_over.len()),
                    "Files packed in the BSP with a stock path replace the stock file for as long as the map is loaded.".to_owned(),
                    packed_over, user(&["Rename the packed assets with the mod prefix and repack the map, unless the replacement is wanted."])));
            }
        }
        let custom_ents: Vec<String> = n
            .classes
            .iter()
            .filter(|c| !c.is_empty() && !ENGINE_CLASSES.contains(&c.as_str()))
            .filter(|c| !stock_fgd.is_empty() && !stock_fgd.contains(*c))
            .cloned()
            .collect();
        let custom_shaders: Vec<String> = n.shaders.keys().filter(|s| !s.is_empty() && !stock_shader(s)).cloned().collect();
        if !custom_ents.is_empty() {
            let from_mod: Vec<&String> = custom_ents.iter().filter(|c| mod_fgd.contains(*c)).collect();
            items.push(item("custom_entities", "entities", Some(m), Severity::Blocker,
                format!("{m}: {} entity classes are not in {}'s stock FGD", custom_ents.len(), t.name),
                format!("These need the mod's game code (client.dll/server.dll), which Workshop items cannot carry. {} of them come from the mod's own FGD.", from_mod.len()),
                custom_ents.clone(),
                user(&["Replace each entity with stock entities (logic_relay, ambient_generic, env_* ...) or remove it.",
                    "Or keep this map in the full mod only (see the release shape decision)."])));
        }
        if !custom_shaders.is_empty() {
            let mats: Vec<String> = custom_shaders.iter().flat_map(|s| n.shaders.get(s).into_iter().flatten().take(20).map(move |m| format!("{s}: {m}"))).collect();
            items.push(item("custom_shaders", "shaders", Some(m), Severity::Blocker,
                format!("{m}: {} materials use shaders stock {} does not have ({})", mats.len(), t.name, custom_shaders.join(", ")),
                "Custom shaders live in game_shader_dx9.dll, which cannot ship on the Workshop; the materials render as errors.".to_owned(),
                mats, user(&["Re-author these materials with stock shaders (LightmappedGeneric, VertexLitGeneric, WorldVertexTransition ...).",
                    "Or keep this map in the full mod only."])));
        }
        s.custom_entities = custom_ents;
        s.custom_shaders = custom_shaders;
        s.changelevels = n.changelevels.clone();
        s.needs_code = !s.custom_entities.is_empty() || !s.custom_shaders.is_empty();
        s.needed_files = n.needed.len();
        if let Some(e) = &n.error {
            items.push(item("map_unreadable", "bsp", Some(m), Severity::Blocker, format!("{m}: the BSP could not be read ({e})"),
                "Compile the map first; the audit reads the compiled BSP.".to_owned(), vec![format!("maps/{m}.bsp")],
                user(&["Compile the map, then run the audit again."])));
        }
        summaries.push(s);
        needs.push(n);
    }
    // Whole release.
    let packed_all: HashSet<String> =
        needs.iter().filter_map(|n| n.bsp.as_ref()).flat_map(|b| b.packed.iter().map(|(p, _)| p.clone())).collect();
    let mut needed: BTreeSet<String> = needs.iter().flat_map(|n| n.needed.iter().cloned()).collect();
    // Unticked in Map assets for some map. A file another audited map still needs ships anyway.
    let left_any: BTreeSet<String> = needs.iter().flat_map(|n| n.left_out.iter().cloned()).collect();
    // Scripts and particles ship whole when the mod has them (manifests, soundscripts, soundscapes).
    for k in scan.files.keys() {
        if (k.starts_with("scripts/") || k.starts_with("particles/")) && t.allows(k) && !left_any.contains(k) {
            needed.insert(k.clone());
        }
    }
    let bsp_refs: BTreeSet<String> = needs
        .iter()
        .filter_map(|n| n.bsp.as_ref())
        .flat_map(|b| b.materials.iter().map(|m| scan::norm(&format!("materials/{m}.vmt"))).chain(b.static_models.iter().cloned()))
        .collect();
    let shipped: Vec<String> = needed.iter().filter(|p| scan.has(p) && t.allows(p)).cloned().collect();
    let shipped_bytes: u64 = shipped.iter().filter_map(|p| scan.files.get(p)).map(|f| f.size).sum();
    let missing: Vec<String> = needed
        .iter()
        .filter(|p| !scan.has(p) && !stock.contains(*p) && !packed_all.contains(*p))
        .filter(|p| !p.contains("/_rt_") && !p.starts_with("materials/_"))
        .cloned()
        .collect();
    if !missing.is_empty() && install.is_some() {
        items.push(item("missing_assets", "assets", None, Severity::Warning,
            format!("{} referenced files are in neither the mod, the maps' pakfiles nor stock {}", missing.len(), t.name),
            "They would show as errors (purple-black, ERROR models, silence) in the clean stock game.".to_owned(),
            missing, user(&["Add the files to the mod, pack them into the map, or change the references."])));
    }
    let overrides: Vec<String> = shipped.iter().filter(|p| stock.contains(*p) && !p.starts_with("maps/")).cloned().collect();
    if !overrides.is_empty() {
        items.push(item("stock_overrides", "overrides", None, Severity::Blocker,
            format!("{} mod files have the path of a stock {} file (the Mansion 4 mistake)", overrides.len(), t.name),
            "A Workshop content item mounts everywhere: these files would replace the stock files in every game the player starts.".to_owned(),
            overrides.clone(),
            decision("What should happen to files that replace stock files?", &["rename_with_prefix", "keep_campaign_only", "drop"], "rename_with_prefix")));
    }
    let content_roots = ["materials/", "models/", "sound/", "particles/"];
    let unprefixed: Vec<String> = shipped
        .iter()
        .filter(|p| content_roots.iter().any(|r| p.starts_with(r)) && !has_prefix(p, &prefix))
        .cloned()
        .collect();
    if !unprefixed.is_empty() {
        let renamable =
            unprefixed.iter().filter(|p| p.starts_with("materials/") && p.ends_with(".vtf") && !bsp_refs.contains(*p)).count();
        items.push(item("unprefixed", "prefix", None, Severity::Warning,
            format!("{} shipped files do not carry the prefix \"{prefix}\"", unprefixed.len()),
            format!("Unprefixed names can collide with other addons. The automatic fix renames the {renamable} textures that only VMTs point at and rewrites those VMTs in the staging copy; the other {} (materials, models, sounds) are named inside compiled BSPs, models or entity keys: rename them in the VMFs and QCs with the prefix and recompile.", unprefixed.len() - renamable),
            unprefixed, auto("prefix_rename")));
    }
    let blocked: Vec<String> = scan.files.keys().filter(|p| needed.contains(*p) && !t.allows(p)).cloned().collect();
    if !blocked.is_empty() {
        items.push(item("blocked_types", "files", None, Severity::Warning,
            format!("{} needed files have types {} does not accept", blocked.len(), t.name),
            "They are left out of the staging copy.".to_owned(), blocked.clone(), auto("drop_blocked_files")));
    }
    let left_all: BTreeSet<String> = left_any.iter().filter(|p| !needed.contains(*p)).cloned().collect();
    if !left_all.is_empty() {
        items.push(item("left_out", "assets", None, Severity::Info,
            format!("{} files are unticked in Map assets: left out on purpose", left_all.len()),
            "They are not copied to the staging copy and are not reported as missing or unused. Tick them again in Map information > Map assets to ship them.".to_owned(),
            left_all.iter().cloned().collect(),
            user(&["Read the list: a file a map needs and the stock game does not have shows as an error in game."])));
    }
    let mut ticks: Vec<Tick> = Vec::new();
    for p in &overrides {
        ticks.push(Tick { file: p.clone(), ship: false, reason: format!("has the path of a stock {} file", t.name) });
    }
    for p in &blocked {
        ticks.push(Tick { file: p.clone(), ship: false, reason: format!("{} does not accept this file type", t.name) });
    }
    if install.is_some() {
        for p in left_all.iter().filter(|p| scan.has(p) && !stock.contains(*p) && !packed_all.contains(*p)) {
            ticks.push(Tick { file: p.clone(), ship: true, reason: format!("a map in the release uses it and stock {} does not have it", t.name) });
        }
    }
    let unused: Vec<String> = scan
        .files
        .keys()
        .filter(|p| ["materials/", "models/", "sound/"].iter().any(|r| p.starts_with(r)) && !needed.contains(*p))
        .filter(|p| !left_all.contains(*p))
        .cloned()
        .collect();
    let unused_bytes: u64 = unused.iter().filter_map(|p| scan.files.get(p)).map(|f| f.size).sum();
    if !unused.is_empty() {
        items.push(item("unused_assets", "assets", None, Severity::Info,
            format!("{} mod files ({} MB) are not used by the {} audited maps", unused.len(), unused_bytes >> 20, maps.len()),
            "They are left out of the staging copy. Files only game code or console commands load are not seen; check the list.".to_owned(),
            unused.clone(), auto("strip_unused")));
    }
    let set: BTreeSet<&String> = maps.iter().collect();
    let outside: Vec<String> = summaries
        .iter()
        .flat_map(|s| s.changelevels.iter().filter(|c| !set.contains(c)).map(move |c| format!("{} -> {c}", s.map)))
        .collect();
    if !outside.is_empty() {
        items.push(item("chain_outside", "transitions", None, Severity::Warning,
            format!("{} level transitions lead to maps outside this release", outside.len()),
            "The player would hit a missing map. Add the maps, or change those trigger_changelevels.".to_owned(), outside,
            user(&["Add the target maps to the release, or retarget the transitions and recompile."])));
    }
    if t.mount_modes.iter().any(|m| m == "campaign") && maps.len() > 1 {
        items.push(item("mount_mode", "transitions", None, Severity::Info, "Campaign or content mount".to_owned(),
            "Campaign items mount only when started from the Workshop menu (stock files stay safe); maps must use changelevel, not map.".to_owned(),
            Vec::new(), decision("How should the item mount?", &["campaign", "content"], "campaign")));
    }
    let menu: Vec<String> = scan
        .files
        .keys()
        .filter(|p| is_menu_file(p))
        .cloned()
        .collect();
    if !menu.is_empty() && t.loads("chapters_menu") == "no" {
        items.push(item("chapters_menu", "menu", None, Severity::Warning,
            format!("{} chapter/menu files will not work as a Workshop item", menu.len()),
            format!("{} does not take chapters or menus from Workshop items; shipped as content they would replace the stock menu.", t.name),
            menu, user(&["Leave chapter and menu files out (the staging copy leaves out cfg/chapter*, resource/ui and menu files).",
                "Name the first map in the store description so players know where to start."])));
    }
    let captions: Vec<String> = scan.files.keys().filter(|p| p.starts_with("resource/closecaption") || p.starts_with("resource/subtitles")).cloned().collect();
    if !captions.is_empty() && t.loads("captions") == "no" {
        items.push(item("captions", "menu", None, Severity::Warning, format!("{} caption files will not load", captions.len()),
            "Workshop VPKs cannot hotload closed caption .dat files (Source-1-Games issue 6590).".to_owned(), captions,
            user(&["Accept no captions in the Workshop version, or keep them for the full mod."])));
    }
    let vscript: Vec<String> = scan.files.keys().filter(|p| p.ends_with(".nut")).cloned().collect();
    if !vscript.is_empty() && t.loads("vscript") == "no" {
        items.push(item("vscript", "scripts", None, Severity::Warning, format!("{} VScript files, which {} does not run", vscript.len(), t.name),
            "This game has no VScript.".to_owned(), vscript, user(&["Replace scripted logic with entity I/O."])));
    }
    if !scan.dlls.is_empty() {
        items.push(item("custom_code", "code", None, Severity::Warning,
            format!("The mod has its own game code ({})", scan.dlls.join(", ")),
            "Workshop items carry content only: anything that needs these DLLs (custom entities, AI, HUD, weapons, shaders) is missing in the stock game.".to_owned(),
            scan.dlls.iter().map(|d| format!("bin/{d}")).collect(),
            user(&["Check each map's custom entities and shaders in this report.", "List the gameplay features that come from code and decide: replace, drop, or full mod only."])));
    }
    if scan.gameinfo.as_ref().is_some_and(|g| g.to_ascii_lowercase().contains("searchpaths")) {
        items.push(item("gameinfo", "code", None, Severity::Info, "gameinfo.txt changes cannot ship".to_owned(),
            "Search paths, mounted VPKs and the title in gameinfo.txt do not apply to a Workshop item; files from the mod's own VPKs are copied into the staging copy instead.".to_owned(),
            vec!["gameinfo.txt".to_owned()], user(&["Make sure nothing depends on extra mounts (they are flattened into the staging copy)."])));
    }    let limit = t.size_limit_mb;
    let over = limit.is_some_and(|l| shipped_bytes > l << 20);
    items.push(item("size", "size", None, if over { Severity::Blocker } else { Severity::Info },
        format!("Shipped size {} MB in {} files{}", shipped_bytes >> 20, shipped.len(), limit.map(|l| format!(" (limit {l} MB)")).unwrap_or_default()),
        t.size_note.clone(), Vec::new(), auto("size_check")));
    items.push(item("pack", "package", None, Severity::Info, format!("Package as {}", t.format), format!("Uploader: {}", t.uploader), Vec::new(), auto("pack")));
    if t.format == "folder_or_vpk" {
        items.push(item("pack_format", "package", None, Severity::Info, "Folder or VPK".to_owned(),
            "One community guide says to upload the folder (the uploader packs it); another uploads a VPK. Installed items arrive as VPK chunks either way.".to_owned(),
            Vec::new(), decision("Which package should the staging copy hold?", &["folder", "vpk", "both"], "folder")));
    }
    if let Some(meta) = &t.metadata_file {
        items.push(item("metadata", "package", None, Severity::Info, format!("Write {meta}"), "Generated in the staging copy from the mod name.".to_owned(), Vec::new(), auto("metadata")));
    }
    items.push(item("thumbnail", "store", None, Severity::Info,
        format!("Preview image {}x{} {}", t.thumbnail.width, t.thumbnail.height, t.thumbnail.format), t.thumbnail.note.clone(), Vec::new(), auto("thumbnails")));
    items.push(item("store_page", "store", None, Severity::Info, "Store page".to_owned(), "Only you can write and capture these.".to_owned(), Vec::new(),
        user(&["Write the title and description (what it is, first map, what is cut from the full mod, credits).",
            "Take 5 or more screenshots in the clean stock game.", "Link or upload the trailer.", "Replace the placeholder preview image."])));
    items.push(item("clean_test", "test", None, Severity::Info, format!("Test in a clean stock {}", t.name), "Play every map from the staging copy with no mod loaded.".to_owned(), Vec::new(),
        user(&["Copy the staging addon into the stock game's custom folder (or subscribe privately after upload).",
            "Play each map start to end; watch the console for missing files and unknown entities.", "Remove the test copy afterwards."])));
    items.push(item("publish", "store", None, Severity::Info, "Press publish".to_owned(), "CSEET never uploads or publishes.".to_owned(), Vec::new(),
        user(&[t.uploader.as_str(), "Set visibility, then publish."])));

    let code_maps = summaries.iter().filter(|s| s.needs_code).count();
    let (shape, why) = if !t.supported() {
        (Shape::FullModOnly, format!("{} cannot take Source 1 maps.", t.name))
    } else if code_maps == 0 {
        (Shape::WorkshopOnly, "No audited map needs custom game code or custom shaders.".to_owned())
    } else if code_maps < summaries.len() {
        (Shape::WorkshopLitePlusFullMod, format!("{code_maps} of {} maps need custom code or shaders: ship the others on the Workshop (after the fixes) and keep the full mod for the rest.", summaries.len()))
    } else {
        (Shape::FullModOnly, format!("All {} audited maps need custom code or shaders; a Workshop lite version would need those features replaced first.", summaries.len()))
    };
    items.push(item("release_shape", "shape", None, Severity::Info, format!("Recommended release shape: {}", shape.id()), why.clone(), Vec::new(),
        decision("Release shape", &["workshop_only", "workshop_lite_plus_full_mod", "full_mod_only"], shape.id())));
    items.sort_by(|a, b| a.severity.cmp(&b.severity));

    Ok(Report {
        target: t.id.clone(),
        target_name: t.name.clone(),
        mod_dir: opts.mod_dir.display().to_string(),
        game_install: install.map(|p| p.display().to_string()),
        prefix,
        scope,
        maps: summaries,
        items,
        shape,
        shape_why: why,
        shipped_files: shipped.len(),
        shipped_bytes,
        unused_files: unused.len(),
        unused_bytes,
        size_limit_mb: limit,
        stock_checked: !stock.is_empty(),
        fgd_checked: !stock_fgd.is_empty(),
        rules_researched: rules::researched().to_owned(),
        sources: t.sources.clone(),
        generated_unix: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        shipped,
        unused,
        bsp_referenced: bsp_refs.into_iter().collect(),
        left_out: left_all.into_iter().collect(),
        ticks,
    })
}

pub fn is_menu_file(p: &str) -> bool {
    p.starts_with("cfg/chapter") || p.starts_with("resource/gamemenu") || p.starts_with("resource/ui/")
        || p.starts_with("scripts/chapters") || p.starts_with("resource/clientscheme") || p.starts_with("resource/sourcescheme")
        || p.starts_with("gamepadui/") || p.starts_with("materials/console/")
}

impl Report {
    pub fn counts(&self) -> (usize, usize, usize) {
        let c = |s| self.items.iter().filter(|i| i.severity == s).count();
        (c(Severity::Blocker), c(Severity::Warning), c(Severity::Info))
    }

    pub fn to_markdown(&self, done: &dyn Fn(&str, Option<&str>) -> bool) -> String {
        use std::fmt::Write as _;
        let mut s = String::new();
        let (b, w, i) = self.counts();
        let _ = writeln!(s, "# Prep for Workshop: {}\n", self.target_name);
        let _ = writeln!(s, "- Mod folder: `{}`\n- Target install: `{}`\n- Scope: {} ({} maps)\n- Prefix: `{}`",
            self.mod_dir, self.game_install.as_deref().unwrap_or("not found"), self.scope, self.maps.len(), self.prefix);
        let _ = writeln!(s, "- Shipped: {} files, {} MB; unused: {} files, {} MB", self.shipped_files, self.shipped_bytes >> 20, self.unused_files, self.unused_bytes >> 20);
        let _ = writeln!(s, "- Stock files checked: {}; stock FGD checked: {}", self.stock_checked, self.fgd_checked);
        let _ = writeln!(s, "- Blockers {b}, warnings {w}, info {i}\n\n## Recommended release shape: `{}`\n\n{}\n", self.shape.id(), self.shape_why);
        let _ = writeln!(s, "## Maps\n\n| Map | BSP | sprp | MB | packed | custom entities | custom shaders | needs code |\n|---|---|---|---|---|---|---|---|");
        for m in &self.maps {
            let _ = writeln!(s, "| {} | {} | {} | {} | {} | {} | {} | {} |", m.map,
                m.bsp_version.map(|v| v.to_string()).unwrap_or_default(), m.sprp_version.map(|v| v.to_string()).unwrap_or_default(),
                m.bsp_bytes >> 20, m.packed_files, m.custom_entities.join(", "), m.custom_shaders.join(", "), m.needs_code);
        }
        let _ = writeln!(s, "\n## Items\n");
        for it in &self.items {
            let mark = if done(&it.id, it.map.as_deref()) { "x" } else { " " };
            let kind = match &it.action {
                Action::Auto { fix } => format!("automatic fix `{fix}`"),
                Action::User { .. } => "user task".to_owned(),
                Action::Decision { .. } => "needs a decision".to_owned(),
            };
            let _ = writeln!(s, "- [{mark}] **{:?}** {} ({kind})\n  - Why: {}", it.severity, it.title, it.why);
            match &it.action {
                Action::User { steps } => {
                    for st in steps {
                        let _ = writeln!(s, "  - Step: {st}");
                    }
                }
                Action::Decision { question, choices, default } => {
                    let _ = writeln!(s, "  - {question} Choices: {} (default `{default}`)", choices.join(" / "));
                }
                Action::Auto { .. } => {}
            }
            for f in it.files.iter().take(15) {
                let _ = writeln!(s, "  - `{f}`");
            }
            if it.count > 15 {
                let _ = writeln!(s, "  - ... {} more", it.count - 15);
            }
        }
        let _ = writeln!(s, "\n## Rule sources (researched {})\n", self.rules_researched);
        for src in &self.sources {
            let _ = writeln!(s, "- {} {}: {}", if src.confirmed { "[official]" } else { "[unconfirmed]" }, src.url, src.says);
        }
        s
    }
}