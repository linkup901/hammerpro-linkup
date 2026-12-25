//! CSEET: 3D skybox alignment tools (`hp_editor::sky_align` with the game's models, `hp_app::sky_align`).

use std::sync::atomic::AtomicBool;

use hp_app::AppState;
use hp_app::sky_align::{SkyAlignJob, VISGROUP};
use hp_editor::sky_align::{
    EdgeStatus, Finding, FindingKind, FindingSeverity, SkyAlignOptions, SkyAlignReport, SkyFixKind, SkyFixRequest,
};
use hp_editor::{Id, ObjRef};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, MAX_NAME, R, edit, obj_json, v3};

const KINDS: [&str; 16] = [
    "wrong_scale_or_camera",
    "gap",
    "hole_in_sky",
    "step_up",
    "step_down",
    "sky_cliff",
    "sky_above_world",
    "unsewn_sky_seam",
    "floating_sky_prop",
    "sunk_sky_prop",
    "misplaced_sky_prop",
    "sky_prop_inside_map",
    "water_break",
    "sky_below_horizon",
    "sky_in_front_of_map",
    "outside_room",
];
const FIXES: [&str; 10] = [
    "all",
    "offset_ground",
    "offset_camera",
    "match_edge",
    "match_water",
    "drop_props",
    "remove_inside_props",
    "fill_holes",
    "plant_props",
    "extend_map_water",
];

domain! { "skybox";
    sky_alignment: Read, "3D skybox alignment",
        "Checks whether the 3D skybox continues the map without a seam. The ground of the sky room is mapped back into \
        the world ((point - sky_camera) * scale) and compared with the ground at the map's edge. Finds: \
        wrong_scale_or_camera (the same height error along the whole edge: value = how much too high), gap, \
        hole_in_sky (a missing tile), step_up, step_down, sky_cliff (sunk sky ground outside the map), \
        sky_above_world (bakes the map black), unsewn_sky_seam, floating_sky_prop, sunk_sky_prop, misplaced_sky_prop (in a river, across the rim of the map or on a cliff), sky_prop_inside_map, \
        water_break (a river that leaves the map stops, changes height or is crossed by sky ground), sky_below_horizon (the 2D sky shows through a narrow slot in the ground; value = degrees), sky_in_front_of_map (a sky hill between the player and another part of the map, which shows through it because the map is drawn over the sky room) and outside_room. Sky ground that is lower than the map inside the map's outline is right and never listed. \
        Heights are in world units; world_pos is where it shows, sky_pos where the geometry is. severity: high (seen \
        from the playable ground, estimated from the ground's shape only), medium, low. Without kind: the counts, the \
        edge and the worst findings; with kind: that kind, paged.",
        {
            "kind": choice("Only this kind.", &KINDS),
            "min_severity": choice("Leave out less severe findings (default low: everything).", &["low", "medium", "high"]),
            "camera": integer("Sky camera entity id (default: the one the game uses).", 1, i64::from(u32::MAX)),
            "height_tolerance": number("Sky ground up to this much higher than the edge is fine (world units, default 16).", 0.0, 4096.0),
            "sink_tolerance": number("Sky ground up to this much lower than the edge is fine (world units, default 32).", 0.0, 4096.0),
            "samples": boolean("Also return the points along the edge that are not fine (paged with limit and offset)."),
            "limit": limit(), "offset": offset(),
        }, [];
    sky_alignment_fix: Edit, "Repair the 3D skybox alignment",
        "Repairs what sky_alignment finds. A preview unless apply is true; then one undo step. fix: all (every repair \
        below in a suitable order, again until nothing changes; the preview tries it and puts the map back), \
        offset_ground \
        (move everything in the sky room by the constant height error), offset_camera (the same by moving only the \
        sky_camera), match_edge (raise or lower the sky displacements at the map's edge to the map's height, faded out \
        over blend units; takes out sky cliffs near the map and ground that comes up through it; the part under the map \
        stays sunk, props move with their ground), match_water (sky water that carries on a river of the map: to the \
        river's height, gaps closed with copies, the bed laid under it), drop_props (floating and \
        sunk sky props onto the sky ground, by their real shape; out of rivers and off cliffs, beside them), remove_inside_props (delete the sky props inside the \
        map's outline), fill_holes (new sky displacement tiles in holes and gaps with the material, power and lightmap \
        scale of the tile next to them, laid between their neighbours, in a visgroup), plant_props (never part of all unless plant is true: covers the new tiles of that visgroup with copies of the props around them, as dense as there), extend_map_water (copies the last water brushes of the map to its edge where its river stops short; this adds brushes to the PLAYABLE map, so it is never part of all). What cannot be repaired for \
        certain is left alone and listed in skipped with the reason. Returns the changes and, after apply, the counts \
        before and after.",
        {
            "fix": choice("Which repair.", &FIXES),
            "apply": boolean("Change the map (default false: preview)."),
            "ids": ids("drop_props and remove_inside_props: only these entities."),
            "blend": number("match_edge: fade out over this many world units (default 1600).", 64.0, 16384.0),
            "keep_cliffs": boolean("match_edge and all: leave steep sky ground near the map as it is (default false: it is smoothed)."),
            "plant": boolean("all: also plant_props on the new tiles (default false)."),
            "visgroup": string("Visgroup of the new tiles (default \"Sky alignment\"; empty: none)."),
            "camera": integer("Sky camera entity id (default: the one the game uses).", 1, i64::from(u32::MAX)),
            "limit": limit(),
        }, ["fix"];
}

fn options(a: &Args<'_>) -> R<SkyAlignOptions> {
    let mut o = SkyAlignOptions::default();
    if a.get("camera").is_some() {
        o.camera = Some(a.id("camera")?);
    }
    if let Some(v) = a.opt_f64("height_tolerance", 0.0, 4096.0)? {
        o.height_tolerance = v;
    }
    if let Some(v) = a.opt_f64("sink_tolerance", 0.0, 4096.0)? {
        o.sink_tolerance = v;
    }
    Ok(o)
}

fn run(state: &AppState, o: &SkyAlignOptions) -> R<(SkyAlignJob, SkyAlignReport)> {
    let job = SkyAlignJob::new(state, o).map_err(|e| e.to_string())?;
    let report = job.run(&AtomicBool::new(false)).map_err(|e| e.to_string())?;
    Ok((job, report))
}

fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn finding_json(f: &Finding) -> Value {
    json!({
        "kind": f.kind.name(),
        "severity": f.severity.name(),
        "value": round(f.value),
        "world_pos": v3(f.world_pos.round()),
        "sky_pos": v3(f.sky_pos.map(round)),
        "world_min": v3(f.extent.min.round()),
        "world_max": v3(f.extent.max.round()),
        "objects": f.objects.iter().take(20).map(|o| obj_json(*o)).collect::<Vec<_>>(),
        "object_count": f.objects.len(),
        "notes": f.notes.iter().map(|n| n.name()).collect::<Vec<_>>(),
    })
}

fn counts(r: &SkyAlignReport) -> Value {
    let map = FindingKind::ALL
        .into_iter()
        .filter_map(|k| {
            let of = |s: FindingSeverity| r.findings.iter().filter(|f| f.kind == k && f.severity == s).count();
            let n = r.count(k);
            (n > 0).then(|| {
                (
                    k.name().to_owned(),
                    json!({
                        "total": n,
                        "high": of(FindingSeverity::High),
                        "medium": of(FindingSeverity::Medium),
                        "low": of(FindingSeverity::Low),
                    }),
                )
            })
        })
        .collect();
    Value::Object(map)
}

fn status_name(s: EdgeStatus) -> &'static str {
    match s {
        EdgeStatus::Ok => "ok",
        EdgeStatus::StepUp => "step_up",
        EdgeStatus::StepDown => "step_down",
        EdgeStatus::Gap => "gap",
        EdgeStatus::NoSky => "no_sky",
        EdgeStatus::Closed => "closed",
    }
}

fn sky_alignment(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let o = options(a)?;
    let kind = a.opt_enum("kind", &KINDS)?.and_then(|k| FindingKind::parse(&k));
    let min = match a.opt_enum("min_severity", &["low", "medium", "high"])?.as_deref() {
        Some("high") => FindingSeverity::High,
        Some("medium") => FindingSeverity::Medium,
        _ => FindingSeverity::Low,
    };
    let (_, r) = run(state, &o)?;
    let list: Vec<&Finding> =
        r.findings.iter().filter(|f| f.severity >= min && kind.is_none_or(|k| f.kind == k)).collect();
    let (shown, total) = page(list, a)?;
    let s = &r.stats;
    let mut out = json!({
        "camera": r.camera,
        "scale": r.space.scale,
        "camera_origin": v3(r.space.camera),
        "room": r.room.map(|b| json!({ "min": v3(b.min), "max": v3(b.max) })),
        "counts": counts(&r),
        "edge": {
            "open_samples": s.edge_open,
            "fine": s.edge_ok,
            "closed_by_walls": s.edge_closed,
            "median_difference": s.median_delta.map(round),
            "sample_distance": s.edge_step,
        },
        "sky": {
            "displacements": s.sky_displacements,
            "props": s.sky_props,
            "props_without_readable_model": s.props_without_model,
        },
        "ms": s.elapsed_ms,
        "total": total,
        "findings": shown.into_iter().map(finding_json).collect::<Vec<_>>(),
    });
    if a.opt_bool("samples")?.unwrap_or(false) {
        let bad: Vec<_> =
            r.samples.iter().filter(|s| !matches!(s.status, EdgeStatus::Ok | EdgeStatus::Closed)).collect();
        let (shown, total) = page(bad, a)?;
        out["sample_total"] = json!(total);
        out["samples"] = shown
            .into_iter()
            .map(|s| {
                json!({
                    "at": v3(s.world_pos.round()),
                    "outward": v3(s.outward.map(round)),
                    "world_z": s.world_z.map(round),
                    "sky_z": s.sky_z.map(round),
                    "difference": s.delta.map(round),
                    "status": status_name(s.status),
                    "visible": s.visible,
                })
            })
            .collect();
    }
    Ok(ToolResult::json(out))
}

fn sky_alignment_fix(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let name = a.opt_enum("fix", &FIXES)?.ok_or("fix is required")?;
    let apply = a.opt_bool("apply")?.unwrap_or(false);
    let limit = a.opt_u64("limit", 1, 1000)?.unwrap_or(100) as usize;
    let visgroup = a.opt_str("visgroup", MAX_NAME)?.unwrap_or(VISGROUP).trim().to_owned();
    let o = options(a)?;
    let cliffs = !a.opt_bool("keep_cliffs")?.unwrap_or(false);
    if name == "all" {
        let vg = Some(visgroup.as_str()).filter(|v| !v.is_empty());
        let label = super::tools::undo_label("sky_alignment_fix");
        let plant = a.opt_bool("plant")?.unwrap_or(false);
        let choice = hp_app::sky_align::RepairOptions { cliffs, plant };
        let r = hp_app::sky_align::repair_all_with(state, &o, vg, &label, choice, apply)?;
        state.runtime.health.recheck |= apply;
        return Ok(ToolResult::json(json!({
            "fix": name,
            "applied": apply && !r.steps.is_empty(),
            "changes": r.steps.iter().map(|s| s.1).sum::<usize>(),
            "steps": r.steps.iter().map(|(k, n)| json!({ "fix": k.name(), "changes": n })).collect::<Vec<_>>(),
            "skipped": r.skipped.iter().take(limit).map(|(o, w)| json!({ "object": o.map(obj_json), "why": w.name() })).collect::<Vec<_>>(),
            "skipped_count": r.skipped.len(),
            "before": r.before.as_ref().map(counts),
            "after": r.after.as_ref().map(counts),
        })));
    }
    let kind = SkyFixKind::parse(&name).ok_or("unknown fix")?;
    let mut req = SkyFixRequest { cliffs, ..SkyFixRequest::new(kind) };
    if let Some(b) = a.opt_f64("blend", 64.0, 16384.0)? {
        req.blend = b;
    }
    if a.get("ids").is_some() {
        let ids: Vec<Id> = a.ids("ids")?;
        if let Some(id) = ids.iter().find(|id| state.doc.scene().entity(**id).is_none()) {
            return Err(format!("no entity {id}"));
        }
        if ids.is_empty() {
            return Err("ids is empty: leave it out to repair everything".to_owned());
        }
        req.only = ids.into_iter().map(ObjRef::Entity).collect();
    }
    let (job, before) = run(state, &o)?;
    let plan = job.plan(state, &before, &req);
    let mut out = json!({
        "fix": name,
        "applied": false,
        "changes": plan.len(),
        "moved": plan.moves.iter().take(limit).map(|(o, d)| json!({ "object": obj_json(*o), "by": v3(d.map(round)) })).collect::<Vec<_>>(),
        "moved_count": plan.moves.len(),
        "reshaped_tiles": plan.tiles.iter().take(limit).map(|(f, _)| f.solid).collect::<Vec<_>>(),
        "reshaped_count": plan.tiles.len(),
        "removed": plan.remove.iter().take(limit).map(|o| obj_json(*o)).collect::<Vec<_>>(),
        "removed_count": plan.remove.len(),
        "new_brushes": plan.create.len(),
        "new_props": plan.plant.len(),
        "skipped": plan.skipped.iter().take(limit).map(|(o, w)| json!({ "object": o.map(obj_json), "why": w.name() })).collect::<Vec<_>>(),
        "skipped_count": plan.skipped.len(),
        "before": counts(&before),
    });
    if apply && !plan.is_empty() {
        let vg = Some(visgroup.as_str()).filter(|v| !v.is_empty());
        edit(state, "sky_alignment_fix", |doc| doc.apply_sky_fix(&plan, "Sky alignment", vg))?;
        state.runtime.health.recheck = true;
        out["applied"] = json!(true);
        out["after"] = counts(&run(state, &o)?.1);
    }
    Ok(ToolResult::json(out))
}

#[cfg(test)]
mod tests {
    use glam::DVec3;
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    /// A flat map of 1024 units in a sky shell, and a sky room whose ground lies `up` world units too high.
    fn map(up: f64) -> hp_app::AppState {
        let mut s = hp_app::testing::test_state();
        s.doc = hp_editor::Document::new_empty();
        let mut brush = |lo: [f64; 3], hi: [f64; 3], m: &str| {
            ok(&mut s, "create_brush", json!({ "min": lo, "max": hi, "material": m }));
        };
        let sky = "tools/toolsskybox";
        let mut shell = |c: [f64; 3], r: f64, lo: f64, hi: f64| {
            let (x0, x1, y0, y1) = (c[0] - r, c[0] + r, c[1] - r, c[1] + r);
            let (z0, z1) = (c[2] + lo, c[2] + hi);
            brush([x0, y0, z0 - 16.0], [x1, y1, z0], sky);
            brush([x0, y0, z1], [x1, y1, z1 + 16.0], sky);
            brush([x0 - 16.0, y0, z0], [x0, y1, z1], sky);
            brush([x1, y0, z0], [x1 + 16.0, y1, z1], sky);
            brush([x0, y0 - 16.0, z0], [x1, y0, z1], sky);
            brush([x0, y1, z0], [x1, y1 + 16.0, z1], sky);
        };
        shell([0.0, 0.0, 0.0], 512.0, -64.0, 2048.0);
        shell([0.0, 0.0, -8000.0], 256.0, -128.0, 512.0);
        brush([-512.0, -512.0, -32.0], [512.0, 512.0, 0.0], "nature/grass");
        // Sky ground as four brushes around the map, sunk by nothing under it.
        let z = -8000.0 + up / 16.0;
        for (lo, hi) in [
            ([-256.0, -256.0], [-32.0, 256.0]),
            ([32.0, -256.0], [256.0, 256.0]),
            ([-32.0, -256.0], [32.0, -32.0]),
            ([-32.0, 32.0], [32.0, 256.0]),
        ] {
            brush([lo[0], lo[1], z - 8.0], [hi[0], hi[1], z], "nature/grass_sky");
        }
        s.doc
            .create_point_entity("sky_camera", DVec3::new(0.0, 0.0, -8000.0), &[("scale".to_owned(), "16".to_owned())])
            .expect("camera");
        s.doc.clear_history();
        s
    }

    #[test]
    fn a_wrong_height_is_found_previewed_and_repaired() {
        let mut s = map(200.0);
        let r = ok(&mut s, "sky_alignment", json!({}));
        assert_eq!(r["findings"][0]["kind"], "wrong_scale_or_camera", "{r}");
        assert_eq!(r["findings"][0]["value"], 200.0, "{r}");
        assert_eq!(r["edge"]["median_difference"], 200.0);
        let one = ok(&mut s, "sky_alignment", json!({ "kind": "gap", "limit": 5, "samples": true }));
        assert_eq!(one["total"], 0, "{one}");
        assert!(one["sample_total"].as_u64().unwrap() > 8, "{one}");
        let steps = s.doc.history_len().0;
        let p = ok(&mut s, "sky_alignment_fix", json!({ "fix": "offset_ground" }));
        assert_eq!((p["applied"].as_bool(), p["moved_count"].as_u64()), (Some(false), Some(4)), "{p}");
        assert_eq!(s.doc.history_len().0, steps, "a preview changes nothing");
        let p = ok(&mut s, "sky_alignment_fix", json!({ "fix": "offset_ground", "apply": true }));
        assert_eq!(p["after"], json!({}), "{p}");
        assert_eq!(s.doc.undo_label(), Some("MCP: sky_alignment_fix"));
        assert!(s.doc.undo());
        assert_eq!(s.doc.history_len().0, steps);
        let was = hp_vmf::write(&s.doc.to_map());
        let p = ok(&mut s, "sky_alignment_fix", json!({ "fix": "all" }));
        assert_eq!((p["applied"].as_bool(), &p["after"]), (Some(false), &json!({})), "{p}");
        assert_eq!(hp_vmf::write(&s.doc.to_map()), was, "the preview puts the map back");
        assert_eq!(s.doc.history_len().0, steps);
        ok(&mut s, "sky_alignment_fix", json!({ "fix": "all", "apply": true }));
        assert_eq!(s.doc.history_len().0, steps + 1, "all in one undo step");
        assert!(s.doc.undo());
        assert_eq!(hp_vmf::write(&s.doc.to_map()), was);
        let p = ok(&mut s, "sky_alignment_fix", json!({ "fix": "match_edge" }));
        assert_eq!(p["changes"], 0);
        assert_eq!(p["skipped"][0]["why"], "not_a_displacement", "{p}");
        err(&mut s, "sky_alignment_fix", json!({ "fix": "paint" }));
        err(&mut s, "sky_alignment_fix", json!({}));
        err(&mut s, "sky_alignment_fix", json!({ "fix": "drop_props", "ids": [999_999] }));
        err(&mut s, "sky_alignment", json!({ "kind": "clouds" }));
    }

    #[test]
    fn a_map_without_a_sky_camera_says_so() {
        let mut s = hp_app::testing::test_state();
        let e = err(&mut s, "sky_alignment", json!({}));
        assert!(e.contains("no sky_camera"), "{e}");
    }

    #[test]
    fn check_for_problems_lists_one_row_per_kind_and_can_be_turned_off() {
        let mut s = map(200.0);
        let codes = |s: &mut hp_app::AppState| -> Vec<String> {
            let r = ok(s, "get_problems", json!({}));
            let all = r["problems"].as_array().expect("problems");
            all.iter().filter_map(|p| p["code"].as_str()).filter(|c| c.starts_with("sky_align_")).map(str::to_owned).collect()
        };
        assert_eq!(codes(&mut s), ["sky_align_wrong_scale_or_camera"]);
        hp_app::automation::apply_command(&mut s, "map sky_alignment enabled off").expect("off");
        assert!(codes(&mut s).is_empty());
        hp_app::automation::apply_command(&mut s, "map sky_alignment enabled on").expect("on");
        assert_eq!(codes(&mut s).len(), 1);
        let r = ok(&mut s, "sky_alignment_fix", json!({ "fix": "offset_camera", "apply": true }));
        assert_eq!(codes(&mut s), Vec::<String>::new(), "{r}");
    }

    /// Real maps with their game content, read only: `CSEET_SKY_MAPS=<a.vmf;b.vmf> CSEET_SKY_GAME=<mod folder>
    /// cargo test -p hammerpro sky_alignment_on_vmf -- --ignored --nocapture`. Prints the report and, for every
    /// repair on a copy in memory, the counts before and after.
    #[test]
    #[ignore]
    fn sky_alignment_on_vmf() {
        let Ok(list) = std::env::var("CSEET_SKY_MAPS") else { return };
        let game = std::env::var("CSEET_SKY_GAME").expect("CSEET_SKY_GAME");
        let libs: Vec<std::path::PathBuf> =
            std::env::var("CSEET_SKY_LIBS").unwrap_or_default().split(';').filter(|l| !l.is_empty()).map(Into::into).collect();
        let profile = hp_fs::games::GameProfile::from_game_dir(std::path::Path::new(&game), &libs).expect("a game");
        let fs = hp_fs::GameFs::for_game(&profile, &hp_fs::MountOptions::default()).expect("mount");
        for path in list.split(';').filter(|p| !p.is_empty()) {
            let load = || hp_editor::Document::from_map(hp_vmf::load(std::path::Path::new(path)).expect("vmf"));
            let mut s = hp_app::testing::test_state_with_assets(hp_app::testing::MockAssets::with_fs(fs.clone()));
            s.doc = load();
            let t = std::time::Instant::now();
            let r = ok(&mut s, "sky_alignment", json!({ "limit": 1 }));
            let first = t.elapsed().as_millis();
            let t = std::time::Instant::now();
            ok(&mut s, "sky_alignment", json!({ "limit": 1 }));
            eprintln!("== {path}\nfirst run {first} ms (models read), again {} ms", t.elapsed().as_millis());
            eprintln!("{} {} {}", r["counts"], r["edge"], r["sky"]);
            for k in super::KINDS {
                let r = ok(&mut s, "sky_alignment", json!({ "kind": k, "limit": 8 }));
                for f in r["findings"].as_array().unwrap() {
                    eprintln!(
                        "  {k} {} value {} at {} {}..{} {} {}",
                        f["severity"], f["value"], f["world_pos"], f["world_min"], f["world_max"], f["objects"][0], f["notes"]
                    );
                }
            }
            let t = std::time::Instant::now();
            let before = hp_vmf::write(&s.doc.to_map());
            let p = ok(&mut s, "sky_alignment_fix", json!({ "fix": "all", "apply": true, "limit": 40, "plant": true }));
            eprintln!("  ALL in {} ms: {p}", t.elapsed().as_millis());
            // The river of the map itself, only when asked for: CSEET_SKY_RIVER=<visgroup>.
            let river = std::env::var("CSEET_SKY_RIVER").ok().filter(|_| path.contains("mill_stream"));
            let mut extended = false;
            if let Some(v) = &river {
                let r = ok(&mut s, "sky_alignment_fix", json!({ "fix": "extend_map_water", "apply": true, "visgroup": v }));
                eprintln!("  RIVER {r}");
                extended = r["applied"] == true;
            }
            for k in super::KINDS {
                let r = ok(&mut s, "sky_alignment", json!({ "kind": k, "limit": 12 }));
                for f in r["findings"].as_array().unwrap() {
                    eprintln!(
                        "  AFTER {k} {} value {} at {} {}..{} {} {}",
                        f["severity"], f["value"], f["world_pos"], f["world_min"], f["world_max"], f["objects"][0], f["notes"]
                    );
                }
            }
            if let Ok(dir) = std::env::var("CSEET_SKY_OUT") {
                let name = std::path::Path::new(path).file_stem().unwrap().to_string_lossy().into_owned();
                let out = std::path::Path::new(&dir).join(format!("{name}_sky.vmf"));
                hp_vmf::save(&s.doc.to_map(), &out).expect("save");
                // The same map opened and saved without a repair, to compare with.
                hp_vmf::save(&load().to_map(), &out.with_file_name(format!("{name}_plain.vmf"))).expect("save");
            }
            if extended {
                assert!(s.doc.undo());
            }
            if p["applied"] == true {
                assert!(s.doc.undo());
                assert_eq!(hp_vmf::write(&s.doc.to_map()), before, "one undo restores the map exactly");
            }
        }
    }
}
