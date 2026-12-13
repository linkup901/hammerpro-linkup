//! Command line front end for Prep for Workshop (the same code the editor and MCP use).
//! workshop_audit <target> <mod_dir> <maps|campaign> <report.md> [staging_dir] [pack_format]
//! The mod folder is only read; fixes go to staging_dir. Nothing is uploaded.

use std::path::PathBuf;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 5 {
        eprintln!("usage: workshop_audit <target> <mod_dir> <maps,comma,separated|campaign> <report.md> [staging_dir] [folder|vpk|both]");
        std::process::exit(2);
    }
    let maps = if a[3] == "campaign" { Vec::new() } else { a[3].split(',').map(str::to_owned).collect() };
    let t0 = std::time::Instant::now();
    let opts = hp_workshop::AuditOptions { target: a[1].clone(), mod_dir: PathBuf::from(&a[2]), maps, ..Default::default() };
    let report = match hp_workshop::run_audit(&opts) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("audit failed: {e}");
            std::process::exit(1);
        }
    };
    eprintln!("audit: {} maps in {:?}", report.maps.len(), t0.elapsed());
    let mut cl = hp_workshop::Checklist::default();
    cl.sync(&report);
    let mut md = cl.to_markdown(&report);
    if let Some(staging) = a.get(5) {
        let mut decisions = std::collections::BTreeMap::new();
        if let Some(f) = a.get(6) {
            decisions.insert("pack_format".to_owned(), f.clone());
        }
        let opts = hp_workshop::FixOptions { staging: PathBuf::from(staging), decisions, ..Default::default() };
        match hp_workshop::apply_fixes(&report, &opts) {
            Ok(r) => {
                md.push_str(&format!(
                    "\n## Staging copy\n\n- Folder: `{}`\n- Files copied: {} ({} MB)\n- Final size: {} MB{}\n- Textures renamed with the prefix: {}\n- VMTs rewritten: {}\n- Unprefixed files kept (named in BSPs/models): {}\n- Left out: {:?}\n- Preview: {:?}\n",
                    r.addon_dir, r.copied_files, r.copied_bytes >> 20, r.final_bytes >> 20,
                    r.vpk.as_ref().map(|v| format!("\n- VPK: `{v}` ({} MB)", r.vpk_bytes >> 20)).unwrap_or_default(),
                    r.renamed.len(), r.rewritten_vmts, r.kept_unprefixed, r.dropped, r.thumbnails));
                for n in &r.notes {
                    md.push_str(&format!("- {n}\n"));
                }
                let _ = cl.save(&PathBuf::from(staging).join("workshop_checklist.json"));
            }
            Err(e) => md.push_str(&format!("\n## Staging copy\n\nFailed: {e}\n")),
        }
    }
    if let Some(p) = PathBuf::from(&a[4]).parent() {
        let _ = std::fs::create_dir_all(p);
    }
    std::fs::write(&a[4], md).expect("write report");
    let (b, w, i) = report.counts();
    println!("shape={} blockers={b} warnings={w} info={i} shipped_mb={} report={}", report.shape.id(), report.shipped_bytes >> 20, a[4]);
}