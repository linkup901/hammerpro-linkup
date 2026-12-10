//! CSEET: Smart Seamless on real maps (ignored; run with HP_SEAMLESS_VMF set to one or more VMF COPIES
//! separated by ';', and `--ignored --nocapture`). It only reads them; HP_SEAMLESS_OUT, when set, is a folder
//! that receives the sewn review copies (never the source folder). HP_SEAMLESS_ALLOW=1 allows large base
//! moves (the prompt in the editor).

use hp_editor::Document;
use hp_editor::seamless::SewConfig;

#[test]
#[ignore]
fn real_maps() {
    let Ok(list) = std::env::var("HP_SEAMLESS_VMF") else {
        eprintln!("set HP_SEAMLESS_VMF");
        return;
    };
    let allow = std::env::var("HP_SEAMLESS_ALLOW").is_ok_and(|v| v == "1");
    for path in list.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let t = std::time::Instant::now();
        let mut doc = Document::open(std::path::Path::new(path)).expect("open");
        let flag = |k: &str, d: bool| std::env::var(k).map_or(d, |v| v == "1");
        let cfg = SewConfig {
            allow_large_base_moves: allow,
            snap_rebase: flag("HP_SEAMLESS_REBASE", SewConfig::default().snap_rebase),
            terrace_survey: flag("HP_SEAMLESS_TERRACE", SewConfig::default().terrace_survey),
            ..SewConfig::default()
        };
        println!("  options: allow {allow} rebase {} terrace {}", cfg.snap_rebase, cfg.terrace_survey);
        let rep = doc.smart_sew(&cfg).expect("smart sew");
        println!("MAP {path}");
        let b = &rep.before;
        let a = &rep.after;
        println!(
            "  displacements {} -> {} | linkable {} -> {} | unlinked meant to join {} -> {} | open linkable {} -> {} | holes {} -> {}",
            b.displacements, a.displacements, b.linkable, a.linkable, b.unlinked, a.unlinked, b.open_linkable, a.open_linkable, b.holes, a.holes
        );
        println!("  counts before {:?}", b.counts);
        println!("  counts after  {:?}", a.counts);
        println!(
            "  snap: candidates {} snapped {} offset_fixed {} changed {} refused {} rebased fields {} links {} -> {} dropped {} kept_axial {}",
            rep.snap.candidates,
            rep.snap.snapped_joins,
            rep.snap.offset_fixed,
            rep.snap.changed,
            rep.snap.refused.len(),
            rep.snap.rebased_fields.len(),
            rep.snap.links_before,
            rep.snap.links_after,
            rep.snap.lost_links_dropped,
            rep.snap.kept_axial
        );
        println!("  needs confirmation: {} units, largest base move {:.0}", rep.snap.needs_confirmation.len(), rep.largest_base_move());
        println!("  ops {} resolvers {:?} reverted {:?}", rep.ops.len(), rep.resolvers, rep.reverted);
        for o in rep.ops.iter().take(30) {
            println!("    {} {} removed {:?} added {:?}", o.0, o.1, o.2, o.3);
        }
        println!(
            "  changed {} added {} removed {} refreshed vertices_plus {} flagged {} | {:.1} s",
            rep.solids_changed.len(),
            rep.solids_added.len(),
            rep.solids_removed.len(),
            rep.refreshed_vertices_plus,
            a.flagged.len(),
            t.elapsed().as_secs_f64()
        );
        for f in a.flagged.iter().take(12) {
            println!("    flagged {} / {} {:?} gap {:.1} at {:.0?}", f.solid_a, f.solid_b, f.class, f.gap, f.at);
        }
        // Re-parse the written text.
        let text = doc.to_vmf_string();
        let doc2 = Document::from_map(hp_vmf::parse(&text).expect("re-parse"));
        let again = doc2.seamless_survey(&cfg);
        println!("  re-parsed: linkable {} unlinked {} hazards {:?}", again.linkable, again.unlinked, again.hazards);
        if let Ok(out) = std::env::var("HP_SEAMLESS_OUT") {
            let src = std::path::Path::new(path);
            let dst = std::path::Path::new(&out).join(format!("{}_smartsew.vmf", src.file_stem().unwrap().to_string_lossy()));
            assert_ne!(dst, src, "never write over the source");
            std::fs::write(&dst, text).expect("write copy");
            println!("  review copy {}", dst.display());
        }
    }
}
