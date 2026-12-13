//! Automatic fixes, applied to a staging copy only. The mod folder is only ever read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::audit::{self, Report};
use crate::rules;
use crate::scan::{self, ModScan, Origin};

pub const ALL_FIXES: &[&str] = &["prefix_rename", "strip_unused", "drop_blocked_files", "pack", "metadata", "thumbnails", "size_check"];
const MARKER: &str = ".cseet_workshop_staging";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FixOptions {
    pub staging: PathBuf,
    /// Fixes to apply; empty means all of ALL_FIXES.
    pub fixes: Vec<String>,
    pub dry_run: bool,
    pub addon_name: String,
    /// Answers to the report's decisions (item id -> choice).
    pub decisions: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FixResult {
    pub dry_run: bool,
    pub staging: String,
    pub addon_dir: String,
    pub copied_files: usize,
    pub copied_bytes: u64,
    pub renamed: Vec<(String, String)>,
    pub rewritten_vmts: usize,
    pub kept_unprefixed: usize,
    pub dropped: BTreeMap<String, usize>,
    pub vpk: Option<String>,
    pub vpk_bytes: u64,
    pub metadata: Option<String>,
    pub thumbnails: Vec<String>,
    pub final_bytes: u64,
    pub over_limit: bool,
    pub notes: Vec<String>,
}

/// Canonical form of a path that may not exist yet: the nearest existing ancestor is resolved.
fn resolved(p: &Path) -> String {
    let mut rest = Vec::new();
    let mut cur = p.to_path_buf();
    let base = loop {
        if let Ok(c) = std::fs::canonicalize(&cur) {
            break c;
        }
        match (cur.file_name().map(|n| n.to_os_string()), cur.parent()) {
            (Some(n), Some(parent)) => {
                rest.push(n);
                cur = parent.to_path_buf();
            }
            _ => break p.to_path_buf(),
        }
    };
    let mut out = base;
    for n in rest.iter().rev() {
        out.push(n);
    }
    let s = out.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    s.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(s)
}

fn inside(child: &Path, parent: &Path) -> bool {
    let cs = resolved(child);
    let ps = resolved(parent);
    cs == ps || cs.starts_with(&format!("{}\\", ps.trim_end_matches('\\')))
}

fn safe_name(s: &str) -> String {
    let n: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c.to_ascii_lowercase() } else { '_' }).collect();
    if n.is_empty() { "addon".to_owned() } else { n }
}

pub fn apply_fixes(report: &Report, opts: &FixOptions) -> Result<FixResult, String> {
    let t = rules::target(&report.target).ok_or("unknown target")?;
    let mod_dir = PathBuf::from(&report.mod_dir);
    if opts.staging.as_os_str().is_empty() {
        return Err("staging folder is required".to_owned());
    }
    if inside(&opts.staging, &mod_dir) || inside(&mod_dir, &opts.staging) {
        return Err("the staging folder must be outside the mod folder (the mod folder is never written)".to_owned());
    }
    if opts.staging.is_dir() && std::fs::read_dir(&opts.staging).map(|mut r| r.next().is_some()).unwrap_or(false)
        && !opts.staging.join(MARKER).is_file()
    {
        return Err("the staging folder is not empty and was not made by Prep for Workshop; pick an empty folder".to_owned());
    }
    let want = |f: &str| opts.fixes.is_empty() || opts.fixes.iter().any(|x| x == f);
    let name = safe_name(if opts.addon_name.is_empty() { &report.prefix } else { &opts.addon_name });
    let addon_dir = opts.staging.join(&name);
    let scan = scan::scan_mod(&mod_dir);
    let mut res = FixResult { dry_run: opts.dry_run, staging: opts.staging.display().to_string(), addon_dir: addon_dir.display().to_string(), ..Default::default() };

    let decision = |id: &str, default: &str| opts.decisions.get(id).cloned().unwrap_or_else(|| default.to_owned());
    let override_choice = decision("stock_overrides", "rename_with_prefix");
    let stock_over: BTreeSet<String> = report
        .items
        .iter()
        .filter(|i| i.id == "stock_overrides")
        .flat_map(|i| i.files.iter().cloned())
        .collect();
    let bsp_refs: BTreeSet<&String> = report.bsp_referenced.iter().collect();

    // What goes in.
    let mut selected: Vec<String> = Vec::new();
    let drop = |why: &str, res: &mut FixResult| *res.dropped.entry(why.to_owned()).or_default() += 1;
    let mut list: Vec<String> = report.shipped.clone();
    if !want("strip_unused") {
        list.extend(report.unused.iter().cloned());
        list.sort();
        list.dedup();
    } else {
        res.dropped.insert("unused".to_owned(), report.unused.len());
    }
    for p in list {
        if !scan.has(&p) {
            continue;
        }
        if want("drop_blocked_files") && !t.allows(&p) {
            drop("blocked file type", &mut res);
            continue;
        }
        if audit::is_menu_file(&p) || p.starts_with("resource/closecaption") {
            drop("chapters/menu/captions", &mut res);
            continue;
        }
        if stock_over.contains(&p) {
            let renamable = p.starts_with("materials/") && p.ends_with(".vtf") && !bsp_refs.contains(&p);
            match override_choice.as_str() {
                "drop" => {
                    drop("replaces a stock file (dropped)", &mut res);
                    continue;
                }
                "rename_with_prefix" if !renamable => {
                    drop("replaces a stock file and cannot be renamed safely", &mut res);
                    continue;
                }
                _ => {}
            }
        }
        selected.push(p);
    }

    // Renames (textures only VMTs point at; see the audit item).
    let mut rename: BTreeMap<String, String> = BTreeMap::new();
    if want("prefix_rename") {
        for p in &selected {
            let unpref = (p.starts_with("materials/") || p.starts_with("models/") || p.starts_with("sound/")) && !audit::has_prefix(p, &report.prefix);
            let over = stock_over.contains(p) && override_choice == "rename_with_prefix";
            if !(unpref || over) {
                continue;
            }
            if p.starts_with("materials/") && p.ends_with(".vtf") && !bsp_refs.contains(p) {
                let rest = &p["materials/".len()..];
                rename.insert(p.clone(), format!("materials/{}/{rest}", report.prefix));
            } else {
                res.kept_unprefixed += 1;
            }
        }
        if res.kept_unprefixed > 0 {
            res.notes.push(format!("{} unprefixed files are named inside compiled BSPs, models or entity keys and were kept as they are: rename them in the VMFs/QCs and recompile (see the unprefixed item).", res.kept_unprefixed));
        }
    }
    // Texture reference rewrite table: "old/path" -> "prefix/old/path" (no materials/, no .vtf).
    let tex_map: Vec<(String, String)> = rename
        .iter()
        .map(|(a, b)| (a["materials/".len()..a.len() - 4].to_owned(), b["materials/".len()..b.len() - 4].to_owned()))
        .collect();
    res.renamed = rename.iter().map(|(a, b)| (a.clone(), b.clone())).take(500).collect();
    if rename.len() > 500 {
        res.notes.push(format!("{} files renamed (first 500 listed).", rename.len()));
    }

    if !opts.dry_run {
        if addon_dir.is_dir() {
            std::fs::remove_dir_all(&addon_dir).map_err(|e| format!("cannot clear {}: {e}", addon_dir.display()))?;
        }
        std::fs::create_dir_all(&addon_dir).map_err(|e| format!("cannot create {}: {e}", addon_dir.display()))?;
        std::fs::write(opts.staging.join(MARKER), b"Made by CSEET Prep for Workshop. Safe to delete.\n").map_err(|e| e.to_string())?;
    }
    for p in &selected {
        let dest_v = rename.get(p).cloned().unwrap_or_else(|| p.clone());
        let size = scan.files.get(p).map_or(0, |f| f.size);
        res.copied_files += 1;
        res.copied_bytes += size;
        if opts.dry_run {
            if p.ends_with(".vmt") && !tex_map.is_empty() {
                if let Some(raw) = scan.read(p) {
                    if rewrite_vmt(&String::from_utf8_lossy(&raw), &tex_map).is_some() {
                        res.rewritten_vmts += 1;
                    }
                }
            }
            continue;
        }
        let dest = addon_dir.join(dest_v.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let rewritten = if p.ends_with(".vmt") && !tex_map.is_empty() {
            scan.read(p).and_then(|raw| rewrite_vmt(&String::from_utf8_lossy(&raw), &tex_map))
        } else {
            None
        };
        if let Some(text) = rewritten {
            std::fs::write(&dest, text).map_err(|e| e.to_string())?;
            res.rewritten_vmts += 1;
            continue;
        }
        match scan.files.get(p).map(|f| &f.origin) {
            Some(Origin::Loose(src)) => {
                std::fs::copy(src, &dest).map_err(|e| format!("copy {}: {e}", src.display()))?;
            }
            Some(Origin::Vpk(_)) => {
                let bytes = scan.read(p).ok_or_else(|| format!("cannot read {p} from the mod VPK"))?;
                std::fs::write(&dest, bytes).map_err(|e| e.to_string())?;
            }
            None => {}
        }
    }
    finish(report, opts, t, &name, &addon_dir, &scan, want, res)
}
/// Rewrites texture values of a VMT that match a renamed texture. Returns None when nothing changed.
pub fn rewrite_vmt(text: &str, tex_map: &[(String, String)]) -> Option<String> {
    let mut out = String::with_capacity(text.len() + 32);
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let mut new_line = line.to_owned();
        let toks = scan::tokens(line);
        if toks.len() >= 2 && (toks[0].starts_with('$') || toks[0].starts_with('%')) {
            let v = toks[1].replace('\\', "/");
            let vl = v.to_ascii_lowercase();
            let vl = vl.trim_end_matches(".vtf");
            if let Some((_, to)) = tex_map.iter().find(|(from, _)| from == vl) {
                if let Some(pos) = line.rfind(toks[1].as_str()) {
                    new_line = format!("{}{}{}", &line[..pos], to, &line[pos + toks[1].len()..]);
                    changed = true;
                }
            }
        }
        out.push_str(&new_line);
    }
    changed.then_some(out)
}

fn dir_size(p: &Path) -> u64 {
    let mut total = 0;
    for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            total += dir_size(&path);
        } else {
            total += e.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    total
}

fn files_under(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            files_under(root, &p, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            out.push((rel.to_string_lossy().replace('\\', "/"), p.clone()));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn finish(
    report: &Report,
    opts: &FixOptions,
    t: &rules::Target,
    name: &str,
    addon_dir: &Path,
    scan: &ModScan,
    want: impl Fn(&str) -> bool,
    mut res: FixResult,
) -> Result<FixResult, String> {
    let title = scan
        .gameinfo
        .as_deref()
        .and_then(|g| {
            let toks = scan::tokens(g);
            toks.windows(2).find(|w| w[0].eq_ignore_ascii_case("game")).map(|w| w[1].clone())
        })
        .unwrap_or_else(|| name.to_owned());
    if want("metadata") {
        match t.metadata_file.as_deref() {
            Some("addoninfo.txt") => {
                let text = format!(
                    "\"AddonInfo\"\n{{\n\taddonSteamAppID\t{}\n\taddontitle\t\"{}\"\n\taddonversion\t1.0\n\taddonauthor\t\"\"\n\taddonDescription\t\"\"\n\taddonContent_Campaign\t{}\n\taddonContent_Map\t1\n}}\n",
                    t.app_id,
                    title.replace('"', "'"),
                    u8::from(report.maps.len() > 1)
                );
                res.metadata = Some(addon_dir.join("addoninfo.txt").display().to_string());
                if !opts.dry_run {
                    std::fs::write(addon_dir.join("addoninfo.txt"), text).map_err(|e| e.to_string())?;
                }
            }
            Some("addon.json") => {
                let aj = hp_gma::AddonJson { title: title.clone(), kind: "map".to_owned(), ignore: vec!["*.psd".to_owned(), "*.vmf".to_owned()], ..Default::default() };
                res.metadata = Some(addon_dir.join("addon.json").display().to_string());
                if !opts.dry_run {
                    std::fs::write(addon_dir.join("addon.json"), aj.to_json()).map_err(|e| e.to_string())?;
                }
            }
            _ => res.notes.push(format!("{} needs no metadata file; title and description are typed in the uploader.", t.name)),
        }
    }
    if want("thumbnails") {
        let (w, h) = (t.thumbnail.width.max(16), t.thumbnail.height.max(16));
        let path = opts.staging.join(format!("{name}_preview_{w}x{h}.jpg"));
        res.thumbnails.push(path.display().to_string());
        if !opts.dry_run {
            let img = image::RgbImage::from_fn(w, h, |x, y| {
                let g = (40 + (y * 60 / h)) as u8;
                let stripe = ((x / 32 + y / 32) % 2 == 0) as u8 * 8;
                image::Rgb([g / 2 + stripe, g / 2 + stripe, g + stripe])
            });
            image::DynamicImage::ImageRgb8(img).save_with_format(&path, image::ImageFormat::Jpeg).map_err(|e| e.to_string())?;
        }
        res.notes.push("The preview image is a placeholder: replace it with a real screenshot before publishing.".to_owned());
    }
    if want("pack") {
        let format = match t.format.as_str() {
            "folder_or_vpk" => opts.decisions.get("pack_format").cloned().unwrap_or_else(|| "folder".to_owned()),
            "vpk" => "vpk".to_owned(),
            "gma" => {
                res.notes.push("Garry's Mod: run gmad.exe create -folder on the addon folder to make the .gma (CSEET does not upload).".to_owned());
                "folder".to_owned()
            }
            "bsp" => {
                res.notes.push(format!("{}: one BSP per item; pack the custom content into each BSP (Pack / clean pak in the compile options).", t.name));
                "folder".to_owned()
            }
            _ => "folder".to_owned(),
        };
        if format == "vpk" || format == "both" {
            let vpk = opts.staging.join(format!("{name}.vpk"));
            res.vpk = Some(vpk.display().to_string());
            if !opts.dry_run {
                let mut files = Vec::new();
                files_under(addon_dir, addon_dir, &mut files);
                res.vpk_bytes = hp_vpk::write_vpk(&vpk, &files).map_err(|e| e.to_string())?;
                if format == "vpk" {
                    let _ = std::fs::remove_dir_all(addon_dir);
                }
            }
        }
    }
    res.final_bytes = if opts.dry_run { res.copied_bytes } else { dir_size(addon_dir).max(res.vpk_bytes) };
    if want("size_check") {
        if let Some(l) = t.size_limit_mb {
            res.over_limit = res.final_bytes > l << 20;
        }
        res.notes.push(format!("Size: {} MB. {}", res.final_bytes >> 20, t.size_note));
    }
    Ok(res)
}