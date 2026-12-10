//! CSEET: transition sync on a real pair of maps (ignored; run with HP_TRANS_A and HP_TRANS_B set to two VMF
//! copies in the same folder and `--ignored --nocapture`). Never point it at live maps: it only reads them,
//! and the copy test works on an in-memory document.

use hp_editor::Document;
use hp_editor::limits::checks::{CheckOptions, NoKnowledge, check_snapshot};
use hp_editor::limits::snapshot::MapSnapshot;
use hp_editor::transition::{self as tr, DiffStatus, ItemKind, MapSummary};

#[test]
#[ignore]
fn real_pair() {
    let (Ok(a), Ok(b)) = (std::env::var("HP_TRANS_A"), std::env::var("HP_TRANS_B")) else {
        eprintln!("set HP_TRANS_A and HP_TRANS_B");
        return;
    };
    let t = std::time::Instant::now();
    let mut here = Document::open(std::path::Path::new(&a)).expect("open a");
    let bname = std::path::Path::new(&b).file_stem().expect("stem").to_string_lossy().into_owned();
    let summary = MapSummary::of_document(&here);
    println!("A landmarks {} changelevels {}", summary.landmarks.len(), summary.changelevels.len());
    let issues = tr::pair_issues_in_folder(&here, &|_, _| true);
    for i in &issues {
        println!("pair issue {} changelevel {} map {} landmark {}", i.code, i.changelevel, i.map, i.landmark);
    }
    let cl = summary
        .changelevels
        .iter()
        .find(|c| tr::map_key(&c.map) == tr::map_key(&bname))
        .expect("a changelevel to B");
    let (_, other) = tr::open_paired(std::path::Path::new(&a), &cl.map).expect("open b");
    for radius in [512.0, 1024.0, 2048.0] {
        let cmp = tr::compare(&here, &other, &cl.landmark, radius).expect("compare");
        println!(
            "radius {radius}: here {} other {} same {} only_here {} only_other {} changed {} | brush {} disp {} prop {} light {} | offset {:?} hint {:?}",
            cmp.here_items,
            cmp.other_items,
            cmp.same,
            cmp.count(DiffStatus::OnlyHere),
            cmp.count(DiffStatus::OnlyOther),
            cmp.count(DiffStatus::Changed),
            cmp.count_kind(ItemKind::Brush),
            cmp.count_kind(ItemKind::Displacement),
            cmp.count_kind(ItemKind::Prop),
            cmp.count_kind(ItemKind::Light),
            cmp.offset(),
            cmp.offset_hint,
        );
    }
    let cmp = tr::compare(&here, &other, &cl.landmark, 1024.0).expect("compare");
    let props: Vec<usize> = cmp
        .diffs
        .iter()
        .enumerate()
        .filter(|(_, d)| d.kind != ItemKind::Displacement)
        .map(|(i, _)| i)
        .take(5)
        .collect();
    let before = here.scene().entities().len();
    let r = here.copy_from_other(&other, &cmp, &props).expect("copy");
    println!("copy {} differences: removed {} added {} (entities {} -> {})", props.len(), r.removed, r.added, before, here.scene().entities().len());
    assert!(here.undo() || props.is_empty());
    for (name, doc) in [("A", &here), ("B", &other)] {
        let p = check_snapshot(&MapSnapshot::capture(doc), &NoKnowledge, &CheckOptions::default());
        let mut counts: std::collections::BTreeMap<&str, (usize, usize)> = std::collections::BTreeMap::new();
        for x in &p {
            if x.code.contains("fog") || x.code.starts_with("changelevel") || x.code == "prop_fade_abrupt" {
                let e = counts.entry(x.code).or_default();
                e.0 += 1;
                e.1 += x.objects.len();
                println!("{name} {} args {:?}", x.code, x.args);
            }
        }
        println!("{name} fog/transition problems: {counts:?}");
    }
    println!("elapsed {:?}", t.elapsed());
}
