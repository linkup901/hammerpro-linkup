//! Inventory of a mod folder (loose files and the mod's own VPKs) and the reference closure of chosen maps.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use crate::bsp::{self, BspInfo};

/// Top-level folders whose files are game content.
pub const CONTENT_DIRS: &[&str] =
    &["maps", "materials", "models", "sound", "scripts", "particles", "resource", "scenes", "cfg", "media", "expressions"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Loose(PathBuf),
    Vpk(PathBuf),
}

#[derive(Clone, Debug)]
pub struct ModFile {
    pub vpath: String,
    pub size: u64,
    pub origin: Origin,
}

#[derive(Default)]
pub struct ModScan {
    pub root: PathBuf,
    pub files: BTreeMap<String, ModFile>,
    pub dlls: Vec<String>,
    pub shader_dlls: Vec<String>,
    pub vpks: Vec<PathBuf>,
    pub fgds: Vec<PathBuf>,
    pub skipped_dirs: Vec<String>,
    pub gameinfo: Option<String>,
    pub archives: Vec<(PathBuf, hp_vpk::VpkArchive)>,
}

fn skip_dir(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with('_') || n.starts_with('.') || n.contains("backup") || n.ends_with("src") || n == "bak"
}

fn junk_file(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains(".bak") || n.contains(".pre-") || n.contains(".before") || n.ends_with(".log") || n.ends_with(".tmp")
        || n.ends_with(".orig") || n.ends_with(".prt") || n.ends_with(".lin") || n.ends_with(".vmx")
        || n.ends_with(".cache") || n.contains("_review")
}

pub fn norm(p: &str) -> String {
    p.replace('\\', "/").trim_start_matches('/').to_ascii_lowercase()
}

pub fn scan_mod(root: &Path) -> ModScan {
    let mut scan = ModScan { root: root.to_path_buf(), ..Default::default() };
    scan.gameinfo = std::fs::read_to_string(root.join("gameinfo.txt")).ok();
    for dir in CONTENT_DIRS {
        walk(root, &root.join(dir), &mut scan);
    }
    for e in std::fs::read_dir(root.join("bin")).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_ascii_lowercase();
        if (n.ends_with(".dll") || n.ends_with(".so") || n.ends_with(".dylib")) && !junk_file(&n) {
            if n.contains("shader") {
                scan.shader_dlls.push(n.clone());
            }
            scan.dlls.push(n);
        }
    }
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let p = e.path();
        let n = e.file_name().to_string_lossy().to_ascii_lowercase();
        if n.ends_with(".fgd") {
            scan.fgds.push(p.clone());
        }
        let is_dir_vpk = n.ends_with("_dir.vpk");
        let is_single = n.ends_with(".vpk") && !n.chars().rev().nth(4).is_some_and(|c| c.is_ascii_digit());
        if is_dir_vpk || is_single {
            if let Ok(v) = hp_vpk::VpkArchive::open(&p) {
                for (path, entry) in v.iter() {
                    let vp = norm(path);
                    scan.files.entry(vp.clone()).or_insert(ModFile { vpath: vp, size: entry.size(), origin: Origin::Vpk(p.clone()) });
                }
                scan.vpks.push(p.clone());
                scan.archives.push((p, v));
            }
        }
    }
    for e in std::fs::read_dir(root.join("fgd")).into_iter().flatten().flatten() {
        if e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("fgd")) {
            scan.fgds.push(e.path());
        }
    }
    scan
}

fn walk(root: &Path, dir: &Path, scan: &mut ModScan) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            if skip_dir(&name) {
                scan.skipped_dirs.push(norm(&p.strip_prefix(root).unwrap_or(&p).to_string_lossy()));
            } else {
                walk(root, &p, scan);
            }
        } else if ft.is_file() && !junk_file(&name) {
            let vp = norm(&p.strip_prefix(root).unwrap_or(&p).to_string_lossy());
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            scan.files.insert(vp.clone(), ModFile { vpath: vp, size, origin: Origin::Loose(p) });
        }
    }
}

impl ModScan {
    pub fn read(&self, vpath: &str) -> Option<Vec<u8>> {
        let f = self.files.get(vpath)?;
        match &f.origin {
            Origin::Loose(p) => std::fs::read(p).ok(),
            Origin::Vpk(v) => self.archives.iter().find(|(p, _)| p == v)?.1.read(vpath).ok().flatten(),
        }
    }

    pub fn has(&self, vpath: &str) -> bool {
        self.files.contains_key(vpath)
    }

    /// Map names (without .bsp) found loose in maps/.
    pub fn maps(&self) -> Vec<String> {
        self.files
            .keys()
            .filter_map(|k| k.strip_prefix("maps/").and_then(|r| r.strip_suffix(".bsp")))
            .filter(|n| !n.contains('/'))
            .map(str::to_owned)
            .collect()
    }
}
/// Game sound name -> wave files, from every soundscript-like text in scripts/.
pub fn soundscripts(scan: &ModScan) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for k in scan.files.keys().filter(|k| k.starts_with("scripts/") && k.ends_with(".txt")) {
        let Some(raw) = scan.read(k) else { continue };
        let text = String::from_utf8_lossy(&raw);
        let toks = tokens(&text);
        let mut depth = 0usize;
        let mut name = String::new();
        let mut i = 0;
        while i < toks.len() {
            match toks[i].as_str() {
                "{" => depth += 1,
                "}" => depth = depth.saturating_sub(1),
                t => {
                    if depth == 0 && toks.get(i + 1).is_some_and(|n| n == "{") {
                        name = t.to_ascii_lowercase();
                    } else if depth >= 1 && t.eq_ignore_ascii_case("wave") {
                        if let Some(v) = toks.get(i + 1) {
                            out.entry(name.clone()).or_insert_with(Vec::new).push(sound_path(v));
                            i += 1;
                        }
                    }
                }
            }
            i += 1;
        }
    }
    out
}

/// KeyValues tokens: quoted or bare strings and braces; // comments skipped.
pub fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let b: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '{' || c == '}' {
            out.push(c.to_string());
            i += 1;
        } else if c == '"' {
            let s = i + 1;
            i = s;
            while i < b.len() && b[i] != '"' {
                i += 1;
            }
            out.push(b[s..i.min(b.len())].iter().collect());
            i += 1;
        } else {
            let s = i;
            while i < b.len() && !b[i].is_whitespace() && b[i] != '{' && b[i] != '}' && b[i] != '"' {
                i += 1;
            }
            out.push(b[s..i].iter().collect());
        }
    }
    out
}

pub fn sound_path(v: &str) -> String {
    let v = v.trim_start_matches(['*', '#', '@', ')', '(', '^', '<', '>', '}', '$', '!', '?', '&', '~', '`', '+', '%']);
    norm(&format!("sound/{v}"))
}

/// The shader of a VMT and the files it references.
pub struct VmtInfo {
    pub shader: String,
    pub textures: Vec<String>,
    pub materials: Vec<String>,
}

pub fn parse_vmt(text: &str) -> VmtInfo {
    let toks = tokens(text);
    let shader = toks.first().map(|s| s.to_ascii_lowercase()).unwrap_or_default();
    let mut textures = Vec::new();
    let mut materials = Vec::new();
    let mut i = 1;
    while i + 1 < toks.len() {
        let k = toks[i].to_ascii_lowercase();
        let v = &toks[i + 1];
        if k == "{" || k == "}" || v == "{" || v == "}" {
            i += 1;
            continue;
        }
        // A path may contain spaces ("my mod/wall 01"); only a value made of numbers is not a file.
        let looks_path = v.chars().any(|c| c.is_ascii_alphabetic())
            && !v.split_ascii_whitespace().all(|t| t.parse::<f64>().is_ok())
            && !v.starts_with('[')
            && !v.starts_with('{')
            && !v.eq_ignore_ascii_case("env_cubemap");
        if k == "include" {
            materials.push(norm(v));
        } else if looks_path && (k.contains("material") || k == "$underwateroverlay") {
            materials.push(norm(&format!("materials/{}.vmt", v.trim_end_matches(".vmt"))));
        } else if looks_path
            && (k.starts_with('$') || k.starts_with('%'))
            && (k.contains("texture") || k.contains("map") || k.contains("mask") || k == "$detail" || k == "$iris")
            && !["scale", "tint", "frame", "transform", "contrast", "saturation", "fresnel", "lightscale", "amount",
                "tint", "blendmode", "factor", "lerp", "alpha", "power", "intensity", "brightness"]
                .iter()
                .any(|w| k.contains(w))
        {
            textures.push(norm(&format!("materials/{}.vtf", v.trim_end_matches(".vtf"))));
        }
        i += 2;
    }
    VmtInfo { shader, textures, materials }
}
/// Everything one map needs, by virtual path, plus the facts the audit reports.
#[derive(Debug, Default)]
pub struct MapNeeds {
    pub map: String,
    pub bsp: Option<BspInfo>,
    pub needed: BTreeSet<String>,
    pub sounds_named: BTreeSet<String>,
    pub changelevels: Vec<String>,
    pub classes: BTreeSet<String>,
    /// shader -> materials using it
    pub shaders: BTreeMap<String, BTreeSet<String>>,
    pub error: Option<String>,
}

const SKY_SIDES: &[&str] = &["rt", "lf", "bk", "ft", "up", "dn"];

pub fn map_needs(scan: &ModScan, map: &str, sounds: &BTreeMap<String, Vec<String>>, stock: &HashSet<String>) -> MapNeeds {
    let mut n = MapNeeds { map: map.to_owned(), ..Default::default() };
    let bsp_v = format!("maps/{map}.bsp");
    let info = match scan.files.get(&bsp_v).map(|f| &f.origin) {
        Some(Origin::Loose(p)) => bsp::read_bsp(p),
        _ => Err(std::io::Error::other("the BSP is not a loose file in maps/")),
    };
    let info = match info {
        Ok(i) => i,
        Err(e) => {
            n.error = Some(e.to_string());
            return n;
        }
    };
    n.needed.insert(bsp_v);
    for extra in [
        format!("maps/{map}.nav"),
        format!("maps/graphs/{map}.ain"),
        format!("maps/{map}_particles.txt"),
        format!("maps/{map}_level_sounds.txt"),
        format!("maps/{map}.lmp"),
        format!("maps/soundcache/{map}.manifest"),
    ] {
        if scan.has(&extra) {
            n.needed.insert(extra);
        }
    }
    let packed: HashSet<&str> = info.packed.iter().map(|(p, _)| p.as_str()).collect();
    let mut mats: Vec<String> = info.materials.iter().map(|m| norm(&format!("materials/{m}.vmt"))).collect();
    let mut models: Vec<String> = info.static_models.clone();
    for e in &info.entities {
        let class = bsp::value(e, "classname").unwrap_or("").to_ascii_lowercase();
        n.classes.insert(class.clone());
        if class == "trigger_changelevel" {
            if let Some(m) = bsp::value(e, "map") {
                n.changelevels.push(m.to_ascii_lowercase());
            }
        }
        for (k, v) in e {
            let kl = k.to_ascii_lowercase();
            let vl = v.to_ascii_lowercase().replace('\\', "/");
            // Keyvalues with spaces are mostly vectors and text; a file path with a space still counts.
            let material_key = (kl.contains("material") || kl == "texture") && vl.contains('/');
            let has_ext = [".mdl", ".vmt", ".spr", ".wav", ".mp3", ".ogg"].iter().any(|x| vl.ends_with(x));
            if vl.contains(':') || (vl.contains(' ') && !has_ext && !material_key) {
                continue;
            }
            if vl.ends_with(".mdl") {
                models.push(norm(&vl));
            } else if vl.ends_with(".vmt") || vl.ends_with(".spr") {
                let p = if vl.starts_with("materials/") { vl.clone() } else { format!("materials/{vl}") };
                mats.push(norm(&p.replace(".spr", ".vmt")));
            } else if vl.ends_with(".wav") || vl.ends_with(".mp3") || vl.ends_with(".ogg") {
                n.needed.insert(sound_path(&vl));
            } else if kl == "skyname" && !vl.is_empty() {
                for s in SKY_SIDES {
                    mats.push(format!("materials/skybox/{vl}{s}.vmt"));
                    let hdr = format!("materials/skybox/{vl}_hdr{s}.vmt");
                    if scan.has(&hdr) {
                        mats.push(hdr);
                    }
                }
            } else if material_key {
                mats.push(norm(&format!("materials/{}.vmt", vl.trim_end_matches(".vmt"))));
            } else if vl.contains('.') && !vl.contains('/') && !vl.contains(' ') && sounds.contains_key(&vl) {
                n.sounds_named.insert(vl.clone());
            }
        }
    }
    for s in &n.sounds_named {
        for w in sounds.get(s).into_iter().flatten() {
            n.needed.insert(w.clone());
        }
    }
    let mut seen_mdl = HashSet::new();
    while let Some(m) = models.pop() {
        if !seen_mdl.insert(m.clone()) {
            continue;
        }
        n.needed.insert(m.clone());
        for s in model_companions(&m) {
            let s = norm(&s);
            if scan.has(&s) {
                n.needed.insert(s);
            }
        }
        let Some(raw) = scan.read(&m) else { continue };
        let Ok(deps) = hp_mdl::read_dependencies(&raw) else { continue };
        for t in &deps.textures {
            let base = norm(t);
            let cands: Vec<String> = deps
                .material_dirs
                .iter()
                .map(|d| norm(&format!("materials/{}/{base}.vmt", norm(d).trim_end_matches('/'))))
                .collect();
            let hit = cands.iter().find(|c| scan.has(c) || stock.contains(*c) || packed.contains(c.as_str()));
            if let Some(c) = hit.or(cands.first()) {
                mats.push(c.clone());
            }
        }
        for inc in deps.include_models {
            models.push(norm(&inc));
        }
    }
    let mut seen_mat = HashSet::new();
    while let Some(m) = mats.pop() {
        if !seen_mat.insert(m.clone()) {
            continue;
        }
        n.needed.insert(m.clone());
        let raw = scan.read(&m);
        if let Some(raw) = raw {
            let v = parse_vmt(&String::from_utf8_lossy(&raw));
            n.shaders.entry(v.shader.clone()).or_default().insert(m.clone());
            n.needed.extend(v.textures);
            mats.extend(v.materials);
        }
    }
    n.bsp = Some(info);
    n
}
/// Every file that ships with a compiled model on the same path: .vvd, the .vtx variants, .phy, .ani.
/// (The audit lists them with the .mdl, so a stock override or a missing part is never half-reported.)
pub fn model_companions(mdl_path: &str) -> Vec<String> {
    let (vvd, vtx) = hp_mdl::sibling_paths(mdl_path);
    let base = vvd.trim_end_matches(".vvd").to_owned();
    let mut out = vec![vvd];
    out.extend(vtx);
    out.push(format!("{base}.phy"));
    out.push(format!("{base}.ani"));
    out
}