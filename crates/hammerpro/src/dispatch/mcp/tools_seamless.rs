//! CSEET: Smart Seamless tools (displacement join survey, smart sew with every resolver as an option, dry
//! runs, the tiling fixes and their chooser, the variant table, overlay types and the settings).

use hp_app::AppState;
use hp_app::settings::SeamlessSettings;
use hp_editor::seamless::tiling::{TilingFix, TilingReport};
use hp_editor::seamless::{SewConfig, SewReport, SurveyReport};
use hp_editor::{FaceRef, Problem};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, MAX_NAME, R, edit, v3};

domain! { "seamless";
    seamless_survey: Read, "Survey displacement joins",
        "Classifies every displacement join with vbsp's neighbour rules (base corners only, 0.01 units): full, \
        mixed_power and t_half are linked; t_uneven, partial, near_miss, offset and rotated are not; stacked sheets, \
        holes and hazards. Returns the counts, linkable (joins vbsp links), unlinked (joins meant to meet, \
        displaced edges within 2 cells, that vbsp will not link), open_linkable (cracks), holes and the flagged \
        joins with a concealment note. Read only.",
        {
            "terrace": boolean("Also find seams whose bases are stacked far apart along the normal (default from the settings, off)."),
            "limit": limit(), "offset": offset(),
        }, [];
    smart_sew: Edit, "Smart sew",
        "Resolves the displacement joins of the map: stale vertices_plus refresh, base-corner snap (snap), re-patch N \
        into M on straight strips and lossless quadrant splits (repatch), fillers of 1, 3 or 6 patches for holes \
        (filler), then the plain, distributed (2 to 6 rows), T-stitch or hold sew (sew). Every stage is re-parsed and \
        undone if it leaves stacked sheets or empty cells. dry_run plans on a copy and changes nothing. A snap that \
        moves bases more than max_base_move units is left out (needs_confirmation) unless allow_large_base_moves. \
        Applied as one undo step (\"Smart sew\"), changed and new solids in the visgroup. Options default to the \
        settings (seamless_settings). For displacements whose edges already line up, sew_displacements (the \
        plain Sew) is the quick local tool; the last stage here includes that same sew.",
        {
            "dry_run": boolean("Plan only, change nothing."),
            "snap": boolean("Base-corner snap."), "repatch": boolean("Re-patch and quadrant splits."),
            "filler": boolean("Fillers for holes."), "sew": boolean("Plain / distributed / T-stitch / hold sew."),
            "rebase": boolean("Re-base whole fields at terraced seams (off by default)."),
            "terrace": boolean("Terraced seam survey (off by default)."),
            "band_max": integer("Rows the distributed sew may move inward.", 2, 6),
            "max_base_move": number("Largest base move without allow_large_base_moves (units).", 0.0, 65536.0),
            "allow_large_base_moves": boolean("Allow base moves above max_base_move (ask the user first)."),
            "hold": ids("Solids that never move; their neighbours fit them."),
            "only": ids("Resolve only joins of these solids."),
            "visgroup": string("Visgroup for the changes (empty: none; default from the settings)."),
            "limit": limit(),
        }, [];
    seamless_tiling: Edit, "Smart tiling",
        "Breaks texture repetition with stock shaders only. fix: variants (matched-edge variants and blend variation \
        from the variant table), roads (the road chain solver, variant changes on tile lines), overlays (seeded \
        info_overlays within the overlay budget), blend (smooth noise in the texture blend: added to the painting of \
        blend materials; plain ground is changed to a mounted blend material of the same texture, at most 45 percent \
        of the other one; without faces or solids only plain materials of 8 or more displacements) or quick (one random rotation and offset of the faces). When nothing changes the \
        report says why. dry_run with blend lists the blend materials that fit, best first (blend_with picks \
        one). faces or solids limit it (default: the whole map; quick needs faces or solids). dry_run reports without changing \
        anything. One undo step.",
        {
            "fix": choice("Which fix.", &["blend", "variants", "roads", "overlays", "quick"]),
            "faces": faces("Limit to these faces."),
            "solids": ids("Limit to every face of these solids."),
            "blend_with": string("Fix blend: the blend material plain ground is changed to (default: the best match)."),
            "dry_run": boolean("Report only."),
        }, ["fix"];
    fix_terrain_tiling: Edit, "Fix terrain tiling",
        "The chooser of a terrain_tiling problem (index from get_problems): fix blend, variants, roads, overlays or quick. \
        blend changes plain ground to a mounted blend material of the same texture and paints a smooth mix \
        (blend_with picks it). dry_run reports what the fix would do and, for blend, lists the materials that fit.",
        {
            "index": integer("Problem index from get_problems.", 0, 1_000_000),
            "fix": choice("Which fix.", &["blend", "variants", "roads", "overlays", "quick"]),
            "blend_with": string("Fix blend: the blend material plain ground is changed to (default: the best match)."),
            "dry_run": boolean("Report only."),
        }, ["index", "fix"];
    seamless_settings: Editor, "Smart Seamless settings",
        "Reads or sets the Smart Seamless settings: sewing options (snap, repatch, filler, sew, band_max, \
        max_base_move, use_visgroup, visgroup), the variant table (one line per material: \"material => variant, \
        variant; size=WxH; band=N; mid; blend=material\"), the overlay types (\"name | road or ground | materials | \
        size=MIN-MAX | aspect=MIN-MAX | align=along/across/fall/free | dist=N | slope=MIN-MAX | share=N | order=N\"), \
        road_keywords, overlay_share and seed. variants and overlay_types are checked before they are stored. Returns \
        the settings and the parsed variant families and overlay types.",
        {
            "snap": boolean("Base-corner snap."), "repatch": boolean("Re-patch."), "filler": boolean("Fillers."),
            "sew": boolean("Sew."), "band_max": integer("Rows of the distributed sew.", 2, 6),
            "max_base_move": number("Largest base move without asking (units).", 0.0, 65536.0),
            "use_visgroup": boolean("Put changes in the visgroup."), "visgroup": string("Visgroup name."),
            "variant_table": string("The whole variant table (replaces it)."),
            "overlay_types": string("The overlay types (replaces them)."),
            "road_keywords": string("Comma separated words that make a material a road."),
            "overlay_share": number("Share of the remaining overlay budget one pass may spend.", 0.0, 1.0),
            "seed": integer("Seed of the variants and overlays.", 0, 4_294_967_295),
            "reset": boolean("Back to the defaults first."),
        }, [];
}

fn survey_json(s: &SurveyReport, limit: usize, offset: usize) -> Value {
    let flagged: Vec<Value> = s
        .flagged
        .iter()
        .skip(offset)
        .take(limit)
        .map(|f| json!({ "solids": [f.solid_a, f.solid_b], "class": f.class.name(), "gap": f.gap, "at": v3(f.at), "note": f.note }))
        .collect();
    json!({
        "displacements": s.displacements,
        "linkable": s.linkable,
        "unlinked": s.unlinked,
        "open_linkable": s.open_linkable,
        "holes": s.holes,
        "counts": s.counts.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<_, _>>(),
        "hazards": s.hazards.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<_, _>>(),
        "flagged_total": s.flagged.len(),
        "flagged": flagged,
    })
}

fn sew_json(r: &SewReport, limit: usize) -> Value {
    json!({
        "applied": r.applied,
        "before": survey_json(&r.before, 0, 0),
        "after": survey_json(&r.after, limit, 0),
        "refreshed_vertices_plus": r.refreshed_vertices_plus,
        "snap": {
            "candidates": r.snap.candidates, "snapped_joins": r.snap.snapped_joins, "changed": r.snap.changed,
            "refused": r.snap.refused.iter().take(limit).map(|(a, b, w)| json!({ "solids": [a, b], "why": w })).collect::<Vec<_>>(),
            "links_before": r.snap.links_before, "links_after": r.snap.links_after,
            "rebased_fields": r.snap.rebased_fields.len(),
            "needs_confirmation": r.snap.needs_confirmation.iter().map(|(ids, mv)| json!({ "solids": ids, "base_move": mv })).collect::<Vec<_>>(),
        },
        "ops": r.ops.iter().map(|(k, n, rem, add)| json!({ "kind": k, "note": n, "removed": rem, "added": add })).collect::<Vec<_>>(),
        "resolvers": r.resolvers.iter().map(|(k, n)| (k.name().to_owned(), json!(n))).collect::<serde_json::Map<_, _>>(),
        "solids_changed": r.solids_changed.len(),
        "solids_added": r.solids_added,
        "solids_removed": r.solids_removed,
        "reverted": r.reverted,
    })
}

fn sew_config(state: &AppState, a: &Args<'_>) -> R<SewConfig> {
    let mut c = state.settings.seamless.sew_config();
    let b = |k: &str, d: bool| -> R<bool> { Ok(a.opt_bool(k)?.unwrap_or(d)) };
    c.do_snap = b("snap", c.do_snap)?;
    c.do_repatch = b("repatch", c.do_repatch)?;
    c.do_filler = b("filler", c.do_filler)?;
    c.do_sew = b("sew", c.do_sew)?;
    c.snap_rebase = b("rebase", c.snap_rebase)?;
    c.terrace_survey = b("terrace", c.terrace_survey)?;
    c.allow_large_base_moves = b("allow_large_base_moves", false)?;
    if let Some(n) = a.opt_u64("band_max", 2, 6)? {
        c.band_max = n as usize;
    }
    if let Some(m) = a.opt_f64("max_base_move", 0.0, 65536.0)? {
        c.max_base_move = m;
    }
    if a.get("hold").is_some() {
        c.hold = a.ids("hold")?;
    }
    if a.get("only").is_some() {
        c.only = Some(a.ids("only")?);
    }
    if let Some(v) = a.opt_str("visgroup", MAX_NAME)? {
        c.visgroup = Some(v.trim().to_owned()).filter(|v| !v.is_empty());
    }
    Ok(c)
}

fn seamless_survey(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let mut c = state.settings.seamless.sew_config();
    if let Some(t) = a.opt_bool("terrace")? {
        c.terrace_survey = t;
    }
    let r = state.doc.seamless_survey(&c);
    let limit = a.opt_u64("limit", 1, 1000)?.unwrap_or(200) as usize;
    let offset = a.opt_u64("offset", 0, u64::from(u32::MAX))?.unwrap_or(0) as usize;
    Ok(ToolResult::json(survey_json(&r, limit, offset)))
}

fn smart_sew(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let c = sew_config(state, a)?;
    let limit = a.opt_u64("limit", 1, 1000)?.unwrap_or(200) as usize;
    if a.opt_bool("dry_run")?.unwrap_or(false) {
        let (_, r) = state.doc.smart_sew_plan(&c);
        return Ok(ToolResult::json(json!({ "dry_run": true, "report": sew_json(&r, limit) })));
    }
    let r = edit(state, "smart_sew", |doc| doc.smart_sew(&c))?;
    state.runtime.health.recheck = true;
    Ok(ToolResult::json(json!({ "dry_run": false, "report": sew_json(&r, limit) })))
}

fn tiling_json(r: &TilingReport, cfg: &hp_editor::seamless::tiling::TilingConfig) -> Value {
    json!({
        "fix": r.fix,
        "note": r.why_nothing(cfg),
        "changed_faces": r.changed_faces,
        "variants": r.variants.as_ref().map(|v| json!({
            "disp_blended": v.disp_blended, "disp_variant": v.disp_variant, "disp_kept_unaligned": v.disp_kept_unaligned,
            "faces_variant": v.faces_variant, "faces_kept_unaligned": v.faces_kept_unaligned, "kept_original": v.kept_original,
            "materials_used": v.materials_used,
        })),
        "roads": r.roads.as_ref().map(|x| json!({
            "faces": x.faces, "chains": x.chains, "anchors": x.anchors, "variant_changes": x.variant_changes,
            "centre_dv_before": x.centre_dv_before, "centre_dv_after": x.centre_dv_after,
            "split_candidates": x.split_candidates.iter().map(|f| face_json(*f)).collect::<Vec<_>>(),
        })),
        "overlays": r.overlays.as_ref().map(|o| json!({
            "existing": o.existing, "budget": o.budget, "placed": o.placed, "per_type": o.per_type,
            "types_without_materials": o.missing_materials,
        })),
        "blend": r.blend.as_ref().map(|b| json!({
            "varied": b.varied,
            "swapped": b.swapped.iter().map(|(from, to, n)| json!({ "from": from, "to": to, "displacements": n })).collect::<Vec<_>>(),
            "plain_left_alone": b.plain.iter().map(|(m, n)| json!({ "material": m, "displacements": n })).collect::<Vec<_>>(),
        })),
    })
}

fn fix_of(a: &Args<'_>) -> R<TilingFix> {
    let f = a.opt_enum("fix", &["blend", "variants", "roads", "overlays", "quick"])?.ok_or("fix is required")?;
    TilingFix::parse(&f).ok_or_else(|| "unknown fix".to_owned())
}

/// The blend fix: looks the ground up in the mounted content. Returns the blend materials that fit, for dry runs.
fn blend_plan(
    state: &AppState,
    a: &Args<'_>,
    fix: TilingFix,
    faces: Option<&[FaceRef]>,
    cfg: &mut hp_editor::seamless::tiling::TilingConfig,
) -> R<Value> {
    let pick = a.opt_str("blend_with", MAX_NAME)?;
    if fix != TilingFix::Blend {
        return if pick.is_some() { Err("blend_with only goes with fix blend".to_owned()) } else { Ok(Value::Null) };
    }
    let plan = hp_app::tiling_blend::plan_of(state, faces, pick)?;
    cfg.blend = plan.content;
    Ok(plan
        .plain
        .iter()
        .map(|g| {
            json!({
                "material": g.material, "displacements": g.displacements, "candidates_total": g.candidates.len(),
                "candidates": g.candidates.iter().take(20).map(|c| json!({
                    "material": c.material, "mixes_in": c.other_texture, "surface_prop": c.surface_prop,
                    "colour_difference": c.colour_difference.map(|d| (d * 1000.0).round() / 1000.0), "in_map": c.in_map,
                })).collect::<Vec<_>>(),
            })
        })
        .collect())
}

fn seamless_tiling(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let fix = fix_of(a)?;
    let mut cfg = state.settings.seamless.tiling_config()?;
    let mut faces: Option<Vec<FaceRef>> = opt_faces(&state.doc, a, "faces")?;
    if a.get("solids").is_some() {
        let ids = a.ids("solids")?;
        let f = faces.get_or_insert_with(Vec::new);
        for id in ids {
            let n = state.doc.scene().solid(id).ok_or_else(|| format!("solid {id} not found"))?;
            f.extend((0..n.solid.sides.len()).map(|i| FaceRef::new(id, i)));
        }
    }
    let fits = blend_plan(state, a, fix, faces.as_deref(), &mut cfg)?;
    if a.opt_bool("dry_run")?.unwrap_or(false) {
        let r = state.doc.tiling_dry_run(fix, &cfg, faces.as_deref());
        return Ok(ToolResult::json(json!({ "dry_run": true, "report": tiling_json(&r, &cfg), "blend_with": fits })));
    }
    let r = edit(state, "seamless_tiling", |doc| match fix {
        TilingFix::Variants => doc.apply_variant_tiling(&cfg, faces.as_deref()),
        TilingFix::Roads => doc.apply_road_solver(&cfg, faces.as_deref()),
        TilingFix::Overlays => doc.apply_tiling_overlays(&cfg, faces.as_deref()),
        TilingFix::Blend => doc.apply_blend_noise(&cfg, faces.as_deref()),
        TilingFix::Quick => {
            let f = faces.clone().unwrap_or_default();
            if f.is_empty() {
                return Err(hp_editor::EditError::Nothing("quick needs faces or solids"));
            }
            doc.vary_texture_alignment(&f, cfg.seed).map(|n| TilingReport { fix: Some("quick"), changed_faces: n, ..TilingReport::default() })
        }
    })?;
    state.runtime.health.recheck = true;
    Ok(ToolResult::json(json!({ "dry_run": false, "report": tiling_json(&r, &cfg) })))
}

fn fix_terrain_tiling(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let fix = fix_of(a)?;
    let index = a.opt_u64("index", 0, 1_000_000)?.ok_or("index is required")? as usize;
    let (problems, _) = super::tools_health::current_problems(state);
    let p: Problem = problems.get(index).cloned().ok_or_else(|| format!("index {index} does not exist ({} problems)", problems.len()))?;
    if p.code != "terrain_tiling" {
        return Err(format!("problem {index} is {}, not terrain_tiling", p.code));
    }
    let mut cfg = state.settings.seamless.tiling_config()?;
    let fits = blend_plan(state, a, fix, Some(&p.faces), &mut cfg)?;
    if a.opt_bool("dry_run")?.unwrap_or(false) {
        let r = state.doc.tiling_dry_run(fix, &cfg, Some(&p.faces));
        return Ok(ToolResult::json(json!({ "dry_run": true, "report": tiling_json(&r, &cfg), "blend_with": fits })));
    }
    let r = edit(state, "fix_terrain_tiling", |doc| doc.fix_terrain_tiling(&p, fix, &cfg))?;
    state.runtime.health.recheck = true;
    Ok(ToolResult::json(json!({ "dry_run": false, "report": tiling_json(&r, &cfg) })))
}

fn settings_json(s: &SeamlessSettings) -> Value {
    let parsed = s.tiling_config();
    json!({
        "snap": s.do_snap, "repatch": s.do_repatch, "filler": s.do_filler, "sew": s.do_sew,
        "band_max": s.band_max, "max_base_move": s.max_base_move, "use_visgroup": s.use_visgroup, "visgroup": s.visgroup,
        "variant_table": s.variant_table, "overlay_types": s.overlay_types, "road_keywords": s.road_keywords,
        "overlay_share": s.overlay_share, "seed": s.seed,
        "variant_families": parsed.as_ref().map(|c| c.variants.families.iter().map(|f| json!({
            "material": f.material, "variants": f.variants, "size": [f.size.0, f.size.1], "band": f.band, "mid": f.mid, "blend": f.blend,
        })).collect::<Vec<_>>()).ok(),
        "overlay_type_list": parsed.as_ref().map(|c| c.overlays.types.iter().map(|t| json!({
            "name": t.name, "road": t.group == hp_editor::seamless::tiling::OverlayGroup::Road, "materials": t.materials,
            "size": [t.size.0, t.size.1], "aspect": [t.aspect.0, t.aspect.1], "min_dist": t.min_dist, "slope": [t.slope.0, t.slope.1], "share": t.share,
        })).collect::<Vec<_>>()).ok(),
        "error": parsed.err(),
    })
}

fn seamless_settings(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let mut s = if a.opt_bool("reset")?.unwrap_or(false) { SeamlessSettings::default() } else { state.settings.seamless.clone() };
    let b = |k: &str, d: &mut bool| -> R<()> {
        if let Some(v) = a.opt_bool(k)? {
            *d = v;
        }
        Ok(())
    };
    b("snap", &mut s.do_snap)?;
    b("repatch", &mut s.do_repatch)?;
    b("filler", &mut s.do_filler)?;
    b("sew", &mut s.do_sew)?;
    b("use_visgroup", &mut s.use_visgroup)?;
    if let Some(n) = a.opt_u64("band_max", 2, 6)? {
        s.band_max = n as usize;
    }
    if let Some(m) = a.opt_f64("max_base_move", 0.0, 65536.0)? {
        s.max_base_move = m;
    }
    if let Some(v) = a.opt_str("visgroup", MAX_NAME)? {
        s.visgroup = v.trim().to_owned();
    }
    if let Some(v) = a.opt_str("variant_table", 1 << 20)? {
        s.variant_table = v.to_owned();
    }
    if let Some(v) = a.opt_str("overlay_types", 1 << 20)? {
        s.overlay_types = v.to_owned();
    }
    if let Some(v) = a.opt_str("road_keywords", 4096)? {
        s.road_keywords = v.to_owned();
    }
    if let Some(v) = a.opt_f64("overlay_share", 0.0, 1.0)? {
        s.overlay_share = v;
    }
    if let Some(v) = a.opt_u64("seed", 0, u64::from(u32::MAX))? {
        s.seed = v;
    }
    s.tiling_config()?;
    state.settings.seamless = s;
    Ok(ToolResult::json(settings_json(&state.settings.seamless)))
}

#[cfg(test)]
mod tests {
    use super::super::semantic_tests::{err, ok};
    use super::*;

    #[test]
    fn the_blend_fix_lists_the_blends_and_uses_the_picked_one() {
        let root = std::env::var_os("HP_SCRATCH").map_or_else(std::env::temp_dir, std::path::PathBuf::from);
        let dir = root.join("hammerpro-mcp-tiling-blend");
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = hp_app::testing::test_state();
        s.assets = Box::new(hp_app::testing::MockAssets::with_fs(hp_app::testing::blend_content(&dir)));
        let faces = hp_app::testing::tiling_field(&mut s.doc, 5, "N/DIRT");
        let r = ok(&mut s, "seamless_tiling", json!({ "fix": "blend", "dry_run": true }));
        assert_eq!(r["report"]["changed_faces"], 25);
        assert_eq!(r["blend_with"][0]["candidates"][0]["material"], "n/patched");
        assert_eq!(r["blend_with"][0]["candidates"].as_array().unwrap().len(), 3);
        assert_eq!(s.doc.face_side(faces[0]).unwrap().material, "N/DIRT");
        err(&mut s, "seamless_tiling", json!({ "fix": "blend", "blend_with": "n/other" }));
        err(&mut s, "seamless_tiling", json!({ "fix": "roads", "blend_with": "n/dirt_glow" }));
        let list = ok(&mut s, "get_problems", json!({ "code": "terrain_tiling" }));
        let index = list["problems"][0]["index"].clone();
        let r = ok(&mut s, "fix_terrain_tiling", json!({ "index": index, "fix": "blend", "blend_with": "n/dirt_glow" }));
        assert_eq!(r["report"]["blend"]["swapped"][0]["to"], "n/dirt_glow");
        assert_eq!(s.doc.face_side(faces[24]).unwrap().material, "n/dirt_glow");
        assert!(s.doc.undo());
        assert_eq!(s.doc.face_side(faces[24]).unwrap().material, "N/DIRT");
    }
}
