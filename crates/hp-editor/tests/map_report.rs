//! CSEET: headless problem-check report over a list of VMFs (read-only).
//!
//! `CSEET_REPORT_LIST` = text file, one VMF path per line (blank lines and `#` comments ignored).
//! `CSEET_REPORT_OUT`  = output folder (per-map CSVs + summary.md + summary.csv).
//! Run: `cargo test -p hp-editor --release --test map_report -- --ignored --nocapture`
//!
//! Material knowledge is the editor's name-based fallback (`NoKnowledge` -> `MaterialFacts::guess`):
//! no game file system or FGD is loaded, so asset/FGD-backed checks report less than the live editor.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use glam::DVec3;
use hp_editor::edicts::{edict_problems, estimate_edicts};
use hp_editor::limits::checks::{NoKnowledge, check_snapshot, check_snapshot_timed};
use hp_editor::limits::snapshot::MapSnapshot;
use hp_editor::limits::{LimitProfile, estimate_limits, limit_problems};
use hp_editor::{Document, FaceRef, Owner};

/// Slivers within this distance of a changelevel trigger are listed as "near a transition".
const NEAR: f64 = 1024.0;

fn face_centre(snap: &MapSnapshot, f: FaceRef) -> Option<(DVec3, DVec3, String)> {
    let s = snap.solids.iter().find(|s| s.id == f.solid)?;
    let face = s.geom.faces.iter().find(|g| g.side_index == f.side)?;
    let c = face.vertices.iter().copied().sum::<DVec3>() / face.vertices.len().max(1) as f64;
    let owner = match s.owner {
        Owner::World => "world".to_owned(),
        Owner::Entity(id) => snap
            .entities
            .iter()
            .find(|e| e.entity.id == id)
            .map_or_else(|| format!("entity {id}"), |e| format!("{} {id}", e.entity.classname)),
    };
    Some((c, face.plane.normal, owner))
}

fn dist_to_box(p: DVec3, lo: DVec3, hi: DVec3) -> f64 {
    (p.max(lo).min(hi) - p).length()
}

fn csv(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "'"))
}

#[test]
#[ignore = "needs CSEET_REPORT_LIST and CSEET_REPORT_OUT"]
fn map_report() {
    let (Some(list), Some(out)) = (std::env::var_os("CSEET_REPORT_LIST"), std::env::var_os("CSEET_REPORT_OUT")) else {
        return;
    };
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let text = std::fs::read_to_string(list).unwrap();
    let mut summary = String::from(
        "map,solids,entities,load_ms,snapshot_ms,checks_ms,limits_ms,edicts_ms,nodraw_sliver,texture_seam_pairs,other_warnings,other_infos,errors,changelevels,slivers_near_changelevel,slowest_checks\n",
    );
    let mut md = String::from("# CSEET headless check report\n\n");
    let mut missing = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let path = Path::new(line);
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        if !path.is_file() {
            missing.push(line.to_owned());
            continue;
        }
        let t = Instant::now();
        let doc = match Document::open(path) {
            Ok(d) => d,
            Err(e) => {
                missing.push(format!("{line} (load failed: {e})"));
                continue;
            }
        };
        let load_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let snap = MapSnapshot::capture(&doc);
        let snap_ms = t.elapsed().as_secs_f64() * 1e3;
        // Warm-up run (allocator, caches), then the timed run.
        let _ = check_snapshot(&snap, &NoKnowledge, &LimitProfile::Stock.check_options());
        // Best of three timed runs: the machine may be busy, the minimum is the check's own cost.
        let mut per: Vec<(&'static str, f64)> = Vec::new();
        let mut problems = Vec::new();
        let mut checks_ms = f64::MAX;
        for _ in 0..3 {
            let mut p = Vec::new();
            let t = Instant::now();
            let r = check_snapshot_timed(&snap, &NoKnowledge, &LimitProfile::Stock.check_options(), Some(&mut p));
            let ms = t.elapsed().as_secs_f64() * 1e3;
            if ms < checks_ms {
                (checks_ms, per, problems) = (ms, p, r);
            }
        }
        let t = Instant::now();
        let limits = estimate_limits(&snap, &NoKnowledge, LimitProfile::Stock);
        let limits_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let edicts = estimate_edicts(&snap);
        let edicts_ms = t.elapsed().as_secs_f64() * 1e3;
        problems.extend(limit_problems(&limits));
        problems.extend(edict_problems(&edicts));

        // Changelevel trigger boxes.
        let mut levels: Vec<(u32, String, DVec3, DVec3)> = Vec::new();
        for e in &snap.entities {
            if !e.entity.classname.eq_ignore_ascii_case("trigger_changelevel") {
                continue;
            }
            let id = e.entity.id;
            let (mut lo, mut hi) = (DVec3::splat(f64::MAX), DVec3::splat(f64::MIN));
            for s in snap.solids.iter().filter(|s| matches!(s.owner, Owner::Entity(x) if x == id)) {
                lo = lo.min(s.geom.aabb.min);
                hi = hi.max(s.geom.aabb.max);
            }
            if lo.x <= hi.x {
                levels.push((id, e.entity.get("map").unwrap_or("").to_owned(), lo, hi));
            }
        }

        let mut counts: BTreeMap<&str, (String, usize, usize)> = BTreeMap::new();
        let mut pcsv = String::from("severity,code,count,objects,faces,message\n");
        let mut scsv = String::from("solid,side,owner,cx,cy,cz,nx,ny,nz,nearest_changelevel,dist\n");
        let mut seamcsv = String::from("solid,side,owner,cx,cy,cz,nx,ny,nz\n");
        let (mut slivers, mut seam_pairs, mut warn, mut info, mut err, mut near) = (0, 0, 0, 0, 0, 0);
        let mut near_lines = String::new();
        for p in &problems {
            // A problem's first arg is its count only when the message starts with it.
            let n = p
                .args
                .first()
                .filter(|a| p.message.starts_with(&format!("{a} ")))
                .and_then(|a| a.parse::<usize>().ok())
                .unwrap_or(1);
            let e = counts.entry(p.code).or_insert((format!("{:?}", p.severity), 0, 0));
            e.1 += n;
            e.2 += p.faces.len().max(p.objects.len());
            let _ = writeln!(
                pcsv,
                "{:?},{},{},{},{},{}",
                p.severity,
                p.code,
                n,
                p.objects.len(),
                p.faces.len(),
                csv(&p.message)
            );
            match p.code {
                "nodraw_sliver" => {
                    slivers += p.faces.len();
                    for f in &p.faces {
                        let Some((c, nn, owner)) = face_centre(&snap, *f) else { continue };
                        let best = levels
                            .iter()
                            .map(|(id, m, lo, hi)| (dist_to_box(c, *lo, *hi), *id, m))
                            .min_by(|a, b| a.0.total_cmp(&b.0));
                        let (dist, lvl) =
                            best.map_or((f64::NAN, String::new()), |b| (b.0, format!("{} -> {}", b.1, b.2)));
                        if dist <= NEAR {
                            near += 1;
                            let _ = writeln!(
                                near_lines,
                                "  - solid {} side {} ({owner}) at ({:.0} {:.0} {:.0}), {dist:.0} u from changelevel {lvl}",
                                f.solid, f.side, c.x, c.y, c.z
                            );
                        }
                        let _ = writeln!(
                            scsv,
                            "{},{},{},{:.2},{:.2},{:.2},{:.3},{:.3},{:.3},{},{:.0}",
                            f.solid,
                            f.side,
                            csv(&owner),
                            c.x,
                            c.y,
                            c.z,
                            nn.x,
                            nn.y,
                            nn.z,
                            csv(&lvl),
                            dist
                        );
                    }
                }
                "texture_seam" => {
                    seam_pairs += n;
                    for f in &p.faces {
                        let Some((c, nn, owner)) = face_centre(&snap, *f) else { continue };
                        let _ = writeln!(
                            seamcsv,
                            "{},{},{},{:.2},{:.2},{:.2},{:.3},{:.3},{:.3}",
                            f.solid,
                            f.side,
                            csv(&owner),
                            c.x,
                            c.y,
                            c.z,
                            nn.x,
                            nn.y,
                            nn.z
                        );
                    }
                }
                _ => match p.severity {
                    hp_editor::Severity::Error => err += n,
                    hp_editor::Severity::Warning => warn += n,
                    hp_editor::Severity::Info => info += n,
                },
            }
        }
        per.sort_by(|a, b| b.1.total_cmp(&a.1));
        let slow = per.iter().take(3).map(|(n, ms)| format!("{n} {ms:.1}")).collect::<Vec<_>>().join("; ");
        std::fs::write(out.join(format!("{name}.problems.csv")), pcsv).unwrap();
        std::fs::write(out.join(format!("{name}.slivers.csv")), scsv).unwrap();
        std::fs::write(out.join(format!("{name}.seams.csv")), seamcsv).unwrap();
        let _ = writeln!(
            summary,
            "{name},{},{},{load_ms:.0},{snap_ms:.0},{checks_ms:.1},{limits_ms:.1},{edicts_ms:.1},{slivers},{seam_pairs},{warn},{info},{err},{},{near},{}",
            snap.solids.len(),
            snap.entities.len(),
            levels.len(),
            slow
        );
        let _ = writeln!(
            md,
            "## {name}\n\n`{line}`  \n{} solids, {} entities; checks {checks_ms:.1} ms, limits {limits_ms:.1} ms, edicts {edicts_ms:.1} ms (load {load_ms:.0} ms, snapshot {snap_ms:.0} ms)  \nslowest checks: {slow}\n",
            snap.solids.len(),
            snap.entities.len()
        );
        let _ = writeln!(md, "| code | severity | count | objects/faces |\n|---|---|---|---|");
        for (code, (sev, n, o)) in &counts {
            let _ = writeln!(md, "| {code} | {sev} | {n} | {o} |");
        }
        let _ = writeln!(md, "\nEdicts estimate: {} used, {} left.", edicts.used, edicts.left());
        for (id, m, lo, hi) in &levels {
            let _ = writeln!(
                md,
                "- trigger_changelevel {id} -> `{m}` box ({:.0} {:.0} {:.0})..({:.0} {:.0} {:.0})",
                lo.x, lo.y, lo.z, hi.x, hi.y, hi.z
            );
        }
        if !near_lines.is_empty() {
            let _ = writeln!(md, "\nNodraw slivers within {NEAR} u of a changelevel:\n{near_lines}");
        }
        md.push('\n');
        eprintln!("report {name}: checks {checks_ms:.1} ms, slivers {slivers}, seams {seam_pairs}");
    }
    if !missing.is_empty() {
        let _ = writeln!(md, "## Skipped\n");
        for m in &missing {
            let _ = writeln!(md, "- `{m}`");
        }
    }
    std::fs::write(out.join("summary.csv"), summary).unwrap();
    std::fs::write(out.join("summary.md"), md).unwrap();
}
