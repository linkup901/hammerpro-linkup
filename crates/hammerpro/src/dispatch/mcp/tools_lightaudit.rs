//! CSEET: the lighting audit tools (ported from the Map Audit Tool's luxel audit and lighting tools, made
//! generic): lightmap cost ranking and budget (calibrated against the compiled BSP), coarser lightmap scale
//! suggestions from the compiler's automatic lightmap scale, light consistency and usage, compile log report,
//! tonemap report, glow sprites, lightmap top-down image and visgroup check. Fixes are one undo step each.

use std::path::{Path, PathBuf};

use hp_app::AppState;
use hp_app::lighting_audit as shared;
use hp_editor::light_audit::{self as la, GlowOptions};
use hp_editor::luxels::{BudgetOptions, LightmapKind, MAX_MAP_LIGHTING};
use hp_editor::{FaceRef, compile_log};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{MAX_NAME, R, edit};

domain! { "lighting audit";
    lightmap_cost: Read, "Lightmap cost ranking and budget",
        "Estimates the lightmap memory of the map before compiling (every lit face, its bump pages and light \
        styles) against the engine's lighting limit, and ranks the faces that cost the most (solid, side, bytes, \
        luxels, lightmap scale, size, displacement). When the compiled BSP is found (next to the map, or bsp) the \
        estimate is calibrated against its real lighting lump: calibration = BSP bytes / estimated bytes.",
        {
            "top": integer("Faces ranked (default 25).", 0, 1000),
            "styles": integer("Light styles per face assumed (default 1).", 1, 4),
            "bsp": string("Compiled BSP to calibrate against (default: the map's name with .bsp next to it)."),
        }, [];
    suggest_lightmap_scales: Edit, "Suggest coarser lightmap scales",
        "Coarser lightmap scales for faces the player never gets close to (high ceilings, roof undersides, far \
        walls, the 3D skybox), from the same rules as the compiler's automatic lightmap scale \
        (-autolightmapscale): distance to the nearest walkable surface, faces near lights kept. Faces with a \
        custom scale are left alone; only coarser scales are suggested. apply sets the chosen scales (all, or \
        indices) in one undo step.",
        {
            "apply": boolean("Set the suggested scales (default false)."),
            "dry_run": boolean("With apply: report what would change without changing anything."),
            "include_custom": boolean("Also faces whose scale was set by hand, when the rules give a coarser one (default false)."),
            "indices": { "type": "array", "items": { "type": "integer", "minimum": 0 }, "maxItems": 100000, "description": "Indices of the suggestions to apply (default all)." },
            "min_scale": integer("Only suggestions reaching at least this scale (default: the setting, 32).", 16, 512),
            "limit": limit(), "offset": offset(),
        }, [];
    light_consistency: Edit, "Light consistency",
        "Lights that share a targetname or a light style (one switch lights them together) but differ in colour \
        or brightness from their group's usual setup, lights with no falloff set, never-fading lights (constant \
        attenuation only), black lights and light_spot cones that cannot work. fix sets mismatched lights to \
        their group's setup (harmonize) and writes the quadratic falloff the compiler assumes (falloff), in one \
        undo step.",
        {
            "fix": boolean("Apply the fixes (default false)."),
            "dry_run": boolean("With fix: list the keyvalues that would change without changing anything."),
            "kinds": strings("Fix kinds: harmonize, falloff (default both).", 2),
            "limit": integer("Mismatches listed (default 100).", 1, 10000),
        }, [];
    light_usage: Read, "Light usage",
        "Lights per switch group (targetname or style), switchable light names against the limit of the active \
        limit profile (different targetnames count, not entities; switchable_level is near above 75% of the \
        limit, where audit_lights starts to warn, and over above it, where the live check is an error), unnamed \
        styled lights, and lights that cost much or do little: very long reach (never-fading, huge brightness), \
        dim lights, lights that can be merged (mergeable: the [keep, remove] pairs of audit_lights' \
        light_redundant findings; merge_fix names the call that merges them), and places where 4 or more switch \
        groups meet (a face keeps 4 styles).",
        { "limit": integer("Items listed per list (default 50).", 1, 10000) }, [];
    compile_log_report: Read, "Compile log report",
        "Reads compile logs (vbsp, vvis, vrad, Hammer Pro's compiler, appended runs) and lists the problems of \
        the last run of each tool: leaks, Error! lines, missing models and materials, limit overflows, light \
        style overflows, broken brushes, displacements, overlays, limits at 75% or more, with what to do, and \
        what is new or fixed since the run before.",
        {
            "path": string("Log file or folder (every .log inside). Default: the map's folder."),
            "limit": integer("Findings listed per run (default 50).", 1, 1000),
        }, [];
    tonemap_report: Read, "Tonemap report",
        "env_tonemap_controller sanity: how many controllers, the auto exposure min/max, bloom scale and tonemap \
        rate the map sets (controller keys or inputs from outputs), inputs aimed at no controller, inverted or \
        out-of-range values. With the compiled BSP, the baked luminance (10th, 50th, 90th percentile) is compared \
        with the exposure range.",
        { "bsp": string("Compiled BSP (default: the map's name with .bsp next to it).") }, [];
    glow_sprites: Edit, "Glow sprites for light-emitting props",
        "Suggests (or adds, or removes) a glow sprite or a small baked light at each light-emitting prop (lamps, \
        lanterns, sconces...: model names with the given words, by default the lamp words audit_lights uses for \
        its fixtures) that has no glow, sprite or light near it. When the compile options have ray tracing glow \
        halos on (rt_glow, -rtglow) the result carries a warning: sprites and halos together glow twice. \
        Added entities carry the tag key (default hp_glow) and go into a visgroup (default Glow sprites), one \
        undo step; strip removes every entity with the tag. Arguments left out take the map's lighting audit \
        settings (lighting_audit_settings).",
        {
            "apply": boolean("Add them (default false: list only)."),
            "dry_run": boolean("With apply or strip: report what would be added or removed without changing anything."),
            "strip": boolean("Remove every entity carrying the tag key (default false)."),
            "kind": choice("sprite (env_sprite, default) or light.", &["sprite", "light"]),
            "tag_key": string("Keyvalue that marks the added entities (default hp_glow)."),
            "visgroup": string("Visgroup of the added entities (default Glow sprites)."),
            "model_words": strings("Model name words of light-emitting props (default: the map's setting, else the built-in lamp words light, lamp, lantern, bulb, sconce...).", 64),
            "material": string("Sprite material (default sprites/light_glow03.vmt)."),
            "scale": number("Sprite scale (default 0.25).", 0.01, 16.0),
            "color": { "type": "array", "items": { "type": "integer", "minimum": 0, "maximum": 255 }, "minItems": 3, "maxItems": 3, "description": "RGB (default 255 220 170)." },
            "brightness": number("Sprite alpha or light brightness (default 160).", 1.0, 2000.0),
            "min_distance": number("Skip props with a glow or light this close (default 48).", 0.0, 1024.0),
            "limit": limit(),
        }, [];
    lightmap_topdown: Read, "Lightmap top-down image",
        "A top-down image of the compiled map's lightmaps: the mean baked brightness of every upward face \
        (brightness) or the lightmap density in units per luxel (density: red fine, green 16, blue coarse), \
        highest face on top. Always saved as a PNG (out, else next to the map, else the temp folder); the \
        result gives its path, size, face count and world bounds.",
        {
            "bsp": string("Compiled BSP (default: the map's name with .bsp next to it)."),
            "mode": choice("brightness (default) or density.", &["brightness", "density"]),
            "size": integer("Longest side in pixels (default 1024).", 64, 8192),
            "z_min": number("Leave out faces below this height.", -65536.0, 65536.0),
            "z_max": number("Leave out faces above this height.", -65536.0, 65536.0),
            "hdr": boolean("Use the HDR lightmaps when there are some (default true)."),
            "out": string("PNG path (default: <map folder>/<bsp name>.lightmap-<mode>.png)."),
        }, [];
    lighting_audit_settings: Edit, "Lighting audit settings",
        "Reads or changes the map's lighting audit settings (kept in the VMF, one undo step): the glow tag key, \
        visgroup, kind (sprite or light), sprite material, scale, colour, brightness and minimum distance, the \
        model words of light-emitting props, the least scale of the coarser lightmap scale suggestions, and the \
        tag keys of the visgroup check. Every other lighting audit tool uses them when a call leaves an argument \
        out. reset puts the defaults back.",
        {
            "glow_tag": string("Tag key of the added glows (one word)."),
            "glow_visgroup": string("Visgroup of the added glows."),
            "glow_kind": choice("sprite or light.", &["sprite", "light"]),
            "glow_material": string("Sprite material."),
            "glow_scale": number("Sprite scale.", 0.01, 16.0),
            "glow_color": { "type": "array", "items": { "type": "integer", "minimum": 0, "maximum": 255 }, "minItems": 3, "maxItems": 3, "description": "RGB." },
            "glow_brightness": number("Sprite alpha or light brightness.", 1.0, 2000.0),
            "glow_min_distance": number("Skip props with a glow or light this close.", 0.0, 1024.0),
            "model_words": strings("Model name words of light-emitting props (empty list: the built-in words).", 64),
            "min_scale": integer("Least scale of the coarser lightmap scale suggestions.", 16, 512),
            "visgroup_tags": strings("Tag keys of the visgroup check (empty list: the glow tag).", 32),
            "reset": boolean("Put every setting back to its default."),
        }, [];
    visgroup_check: Edit, "Visgroup check",
        "Entities added by tools (carrying one of the tag keys, default the settings' tags or the glow tag) that are in no \
        visgroup. fix puts them into a visgroup per tag (the glow visgroup for the glow tag, else \"Tagged: \
        <tag>\" or name), one undo step.",
        {
            "tags": strings("Tag keys to check (default hp_glow).", 32),
            "fix": boolean("Put them into visgroups (default false)."),
            "dry_run": boolean("With fix: report what would be moved without changing anything."),
            "name": string("Visgroup for all of them (default: one per tag)."),
        }, [];
    lighting_audit: Read, "Lighting audit (every section)",
        "The whole lighting audit in one report, by section, as the Lighting audit window shows it: fixtures \
        (Optimize the map's light findings by code and the fix kinds of audit_lights), switch_groups \
        (light_consistency), usage (light_usage, with the one switchable light count and its thresholds), \
        lightmaps (the lightmap budget of lightmap_cost), glow (glow_sprites suggestions and the -rtglow double \
        glow warning) and tonemap (tonemap_report). Counts only; each section names the tool that lists the \
        details and applies the fixes.",
        { "sections": strings("Sections wanted: fixtures, switch_groups, usage, lightmaps, glow, tonemap (default all).", 6) }, [];
    show_lighting_audit: Editor, "Show the Lighting audit window",
        "Opens (or closes with open false) the Lighting audit window (Map > Lighting > Lighting audit): lamps and \
        wasted lights with the merge fix, switch groups with the harmonize switch group and falloff fixes, light \
        usage, lightmaps, glow sprites and tonemap, each with select and fix buttons.",
        { "open": boolean("Open (default) or close.") }, [];
}

const MAX_PATH: usize = 1024;

fn rgb(a: &super::tools::Args<'_>, key: &str) -> R<Option<[u8; 3]>> {
    let Some(v) = a.get(key) else { return Ok(None) };
    let arr = v.as_array().ok_or_else(|| format!("{key} must be 3 integers 0-255"))?;
    let c: Vec<u8> = arr.iter().filter_map(Value::as_u64).filter(|x| *x <= 255).map(|x| x as u8).collect();
    if c.len() != 3 || arr.len() != 3 {
        return Err(format!("{key} must be 3 integers 0-255"));
    }
    Ok(Some([c[0], c[1], c[2]]))
}

fn indices(a: &super::tools::Args<'_>, key: &str) -> R<Option<Vec<usize>>> {
    let Some(v) = a.get(key) else { return Ok(None) };
    let arr = v.as_array().ok_or_else(|| format!("{key} must be a list of indices"))?;
    arr.iter().map(|x| x.as_u64().map(|i| i as usize).ok_or_else(|| format!("{key} must be a list of indices"))).collect::<R<Vec<_>>>().map(Some)
}

/// The map's compiled BSP: `bsp` when given, else the map's name with .bsp next to it, else in a sibling
/// "maps" folder of the game.
fn bsp_path(state: &AppState, a: &super::tools::Args<'_>) -> R<Option<PathBuf>> {
    if let Some(p) = a.opt_str("bsp", MAX_PATH)? {
        let p = local_path(p)?;
        return if p.is_file() { Ok(Some(p)) } else { Err(format!("no file at {}", p.display())) };
    }
    let Some(map) = state.doc.path() else { return Ok(None) };
    let next = map.with_extension("bsp");
    Ok(next.is_file().then_some(next))
}

fn read_facts(path: &Path, hdr: bool) -> R<hp_bsp::lighting::LightingFacts> {
    let bsp = hp_bsp::Bsp::open(path).map_err(|e| e.to_string())?;
    hp_bsp::lighting::LightingFacts::read(&bsp, hdr).map_err(|e| e.to_string())
}

fn lightmap_cost(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let top = a.opt_u64("top", 0, 1000)?.unwrap_or(25) as usize;
    let styles = a.opt_u64("styles", 1, 4)?.unwrap_or(1) as u32;
    let bsp = bsp_path(state, a)?;
    let kinds = crate::dispatch::lighting::material_kinds(state);
    let kind = |m: &str| kinds.get(m).copied().unwrap_or(LightmapKind::Flat);
    let opts = BudgetOptions { styles, top, visible_only: false, tiny_scale: 4.0 };
    let b = state.doc.lightmap_budget(&opts, &kind);
    let ranking: Vec<Value> = b
        .top
        .iter()
        .map(|f| {
            json!({
                "solid": f.face.solid, "side": f.face.side, "bytes": f.bytes, "luxels": f.luxels,
                "scale": f.scale, "dims": f.dims, "displacement": f.displacement,
                "entity_class": state.doc.solid_owner_class(f.face.solid).unwrap_or("worldspawn"),
                "share": (f.bytes as f64 / b.bytes.max(1) as f64 * 10_000.0).round() / 10_000.0,
            })
        })
        .collect();
    let mut out = json!({
        "faces": b.faces, "luxels": b.luxels, "estimated_bytes": b.bytes, "limit_bytes": MAX_MAP_LIGHTING,
        "limit_fraction": (b.fraction() * 10_000.0).round() / 10_000.0, "over_limit": b.over_limit(),
        "tiny_scale_faces": b.tiny_faces, "wide_faces": b.wide_faces,
        "oversized_displacements": b.oversized_displacements, "ranking": ranking,
    });
    if let Some(p) = bsp {
        let f = read_facts(&p, false)?;
        let actual = f.ldr_bytes;
        let ratio = if b.bytes == 0 { 0.0 } else { actual as f64 / b.bytes as f64 };
        out["calibration"] = json!({
            "bsp": p.display().to_string(), "bsp_lighting_bytes": actual, "bsp_hdr_lighting_bytes": f.hdr_bytes,
            "bsp_lit_faces": f.faces.len(), "bsp_luxels": f.luxels(),
            "ratio": (ratio * 1000.0).round() / 1000.0,
            "luxel_ratio": ((f.luxels() as f64 / b.luxels.max(1) as f64) * 1000.0).round() / 1000.0,
            "calibrated_bytes": (b.bytes as f64 * ratio).round() as u64,
            "note": "ratio = compiled lighting lump / estimate; the compiler splits big faces and pads small ones, so a ratio far from 1 means the map changed since the compile or many faces are split",
        });
    } else {
        out["calibration"] = json!(null);
    }
    Ok(ToolResult::json(out))
}

struct ByName;
impl hp_bspc::MaterialSource for ByName {
    fn facts(&self, name: &str) -> hp_bspc::MaterialFacts {
        hp_bspc::materials::facts_by_name(name)
    }
}

/// Coarser scales from the compiler's automatic lightmap scale, mapped back to the document's faces.
pub(crate) fn coarser_scales(doc: &hp_editor::Document, min_scale: i32, include_custom: bool) -> (Vec<(FaceRef, i32, i32, f64, bool)>, hp_bspc::autoscale::AutoScaleReport) {
    let map = doc.to_map();
    let scale_of = |c: &hp_bspc::autoscale::ScaleChange| {
        let e = if c.entity == 0 { Some(&map.world) } else { map.entities.get(c.entity - 1) };
        e.and_then(|e| e.solids.get(c.solid)).and_then(|s| s.sides.get(c.side)).map_or(16, |s| if s.lightmap_scale > 0 { s.lightmap_scale } else { 16 })
    };
    let (changes, report) = if include_custom {
        // Same rules, as if no face had a scale of its own; compared with the scale each face has now.
        let mut reset = map.clone();
        for e in std::iter::once(&mut reset.world).chain(reset.entities.iter_mut()) {
            for side in e.solids.iter_mut().flat_map(|s| s.sides.iter_mut()) {
                side.lightmap_scale = 16;
            }
        }
        let (c, r) = hp_bspc::autoscale::plan(&reset, &ByName);
        (c.into_iter().map(|mut c| { c.from = scale_of(&c); c }).collect::<Vec<_>>(), r)
    } else {
        hp_bspc::autoscale::plan(&map, &ByName)
    };
    let list = changes
        .into_iter()
        .filter(|c| c.to > c.from && c.to >= min_scale)
        .filter_map(|c| {
            let e = if c.entity == 0 { &map.world } else { map.entities.get(c.entity - 1)? };
            let solid = e.solids.get(c.solid)?.id;
            doc.scene().solid(solid)?;
            Some((FaceRef::new(solid, c.side), c.from, c.to, c.area, c.skybox))
        })
        .collect();
    (list, report)
}

fn suggest_lightmap_scales(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let apply = a.opt_bool("apply")?.unwrap_or(false);
    let min_scale = a.opt_u64("min_scale", 16, 512)?.map_or(state.doc.light_audit_settings().min_scale, |v| v as i32);
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    let include_custom = a.opt_bool("include_custom")?.unwrap_or(false);
    let picked = indices(a, "indices")?;
    let (list, auto) = coarser_scales(&state.doc, min_scale, include_custom);
    let bytes = |area: f64, s: i32| area / f64::from(s * s) * 4.0;
    let saved: f64 = list.iter().map(|(_, f, t, area, _)| bytes(*area, *f) - bytes(*area, *t)).sum();
    let rows: Vec<Value> = list
        .iter()
        .enumerate()
        .map(|(i, (face, from, to, area, sky))| {
            json!({ "index": i, "solid": face.solid, "side": face.side, "from": from, "to": to,
                    "area": area.round(), "skybox": sky, "saved_bytes": (bytes(*area, *from) - bytes(*area, *to)).round() })
        })
        .collect();
    let total = list.len();
    let mut out = json!({
        "suggestions": total, "saved_bytes_estimate": saved.round(),
        "checked": { "lit_faces": auto.faces, "coarser_any": auto.coarser, "finer_not_suggested": auto.finer, "custom_scale_kept": auto.custom },
    });
    if apply {
        let chosen: Vec<(FaceRef, i32)> = match &picked {
            Some(ix) => ix.iter().filter_map(|i| list.get(*i)).map(|x| (x.0, x.2)).collect(),
            None => list.iter().map(|x| (x.0, x.2)).collect(),
        };
        if dry {
            out["dry_run"] = json!(true);
            out["would_apply"] = json!(chosen.len());
        } else {
            let n = edit(state, "suggest_lightmap_scales", |doc| doc.set_lightmap_scales(&chosen))?;
            state.runtime.health.recheck = true;
            out["applied"] = json!(n);
        }
    }
    let (rows, _) = page(rows, a)?;
    out["rows"] = json!(rows);
    Ok(ToolResult::json(out))
}

fn light_consistency(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let fix = a.opt_bool("fix")?.unwrap_or(false);
    let kinds = a.strings("kinds", 2)?;
    if let Some(bad) = kinds.iter().find(|k| !matches!(k.as_str(), "harmonize" | "falloff")) {
        return Err(format!("unknown fix kind '{bad}' (harmonize, falloff)"));
    }
    let limit = a.opt_u64("limit", 1, 10000)?.unwrap_or(100) as usize;
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    let r = state.doc.light_consistency();
    let mismatches: Vec<Value> = r
        .mismatches
        .iter()
        .take(limit)
        .map(|m| {
            json!({ "id": m.id, "group": m.group, "reference": m.reference,
                    "color_diff": (m.color_diff * 1000.0).round() / 1000.0,
                    "brightness": m.brightness.round(), "reference_brightness": m.reference_brightness.round(),
                    "falloff_differs": m.falloff_differs, "reference_light": m.reference_light })
        })
        .collect();
    let mut out = json!({
        "lights": r.lights, "groups": r.groups, "mismatched": r.mismatches.len(), "mismatches": mismatches,
        "no_falloff": r.no_falloff, "constant_only": r.constant_only, "black": r.black, "bad_cones": r.bad_cones,
    });
    if fix {
        let all = kinds.is_empty();
        let fixes = state.doc.light_consistency_fixes(
            &r,
            all || kinds.iter().any(|k| k == "harmonize"),
            all || kinds.iter().any(|k| k == "falloff"),
        );
        out["fixed"] = if fixes.is_empty() {
            json!(0)
        } else if dry {
            out["dry_run"] = json!(true);
            out["would_change"] = json!(fixes.iter().map(|(id, k, v)| json!({ "id": id, "key": k, "value": v })).collect::<Vec<_>>());
            json!(0)
        } else {
            let label = super::tools::undo_label("light_consistency");
            json!(edit(state, "light_consistency", |doc| doc.set_entity_values(&label, &fixes))?)
        };
        state.runtime.health.recheck = true;
    }
    Ok(ToolResult::json(out))
}

fn light_usage(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let limit = a.opt_u64("limit", 1, 10000)?.unwrap_or(50) as usize;
    let max = state.runtime.health.profile.max_switchable_lights();
    let r = state.doc.light_usage(max);
    let merge_fix = if r.mergeable.is_empty() { Value::Null } else { json!({ "tool": "audit_lights", "arguments": { "fix": true, "kinds": ["merge"] } }) };
    Ok(ToolResult::json(json!({
        "lights": r.lights, "spots": r.spots, "named_lights": r.named_lights,
        "switchable_names": r.switchable_names, "switchable_limit": r.limit, "over_limit": r.over_limit(),
        "switchable_level": r.switchable_level().id(), "switchable_warn_above": r.limit * 3 / 4,
        "mergeable_source": "audit_lights light_redundant", "merge_fix": merge_fix,
        "styled_unnamed": r.styled_unnamed,
        "groups": r.groups.iter().take(limit).map(|g| json!({ "key": g.key, "lights": g.lights.len(), "ids": g.lights })).collect::<Vec<_>>(),
        "group_count": r.groups.len(),
        "dim": r.dim.iter().take(limit).collect::<Vec<_>>(), "dim_count": r.dim.len(),
        "mergeable": r.mergeable.iter().take(limit).collect::<Vec<_>>(), "mergeable_groups": r.mergeable.len(),
        "removable_by_merging": r.removable_by_merging(),
        "expensive": r.expensive.iter().take(limit).map(|(id, reach)| json!({ "id": id, "reach": if reach.is_finite() { json!(reach.round()) } else { json!("never fades") } })).collect::<Vec<_>>(),
        "expensive_count": r.expensive.len(),
        "style_risk": r.style_risk.iter().take(limit).map(|(id, n)| json!({ "near": id, "switch_groups": n })).collect::<Vec<_>>(),
    })))
}

fn log_files(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth > 0 {
                log_files(&p, depth - 1, out);
            }
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("log")) {
            out.push(p);
        }
        if out.len() >= 200 {
            return;
        }
    }
}

/// The join of the compile log report with the one compile log rule table: upstream's `hp_compile::knowledge`
/// (the table of `get_compile_log` and of the compile window) through its CSEET extension
/// `hp_compile::knowledge_cseet`. `hp-editor` keeps the log reader and the run comparison.
fn log_rules(line: &str) -> Option<compile_log::LogVerdict> {
    use compile_log::LogSeverity;
    use hp_compile::Severity;
    let v = hp_compile::knowledge_cseet::classify(line)?;
    let severity = match v.severity {
        Severity::Error => LogSeverity::Error,
        Severity::Warning => LogSeverity::Warning,
        Severity::Info | Severity::Success => LogSeverity::Info,
    };
    Some(compile_log::LogVerdict { code: v.code, severity, advice: v.advice, also: v.also })
}

/// What to do about a finding, in the words of `get_compile_log` (null when the shared table has no entry).
fn log_fix(example: &str) -> Value {
    use hp_compile::knowledge::Fix;
    match hp_compile::knowledge_cseet::classify(example).and_then(|v| v.fix) {
        Some(Fix::GoToLocation) => json!({ "fix": "go_to_location", "tools": ["select_objects", "frame_objects"] }),
        Some(Fix::OpenProblems) => json!({ "fix": "problems", "tools": ["check_problems", "fix_problems"] }),
        Some(Fix::OpenDocs(url)) => json!({ "fix": "docs", "url": url }),
        Some(Fix::LoadLeak) => json!({ "fix": "load_leak", "tools": ["load_pointfile", "get_leak"] }),
        None => Value::Null,
    }
}

fn compile_log_report(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let limit = a.opt_u64("limit", 1, 1000)?.unwrap_or(50) as usize;
    let root = match a.opt_str("path", MAX_PATH)? {
        Some(p) => local_path(p)?,
        None => map_dir(state)?,
    };
    let mut files = Vec::new();
    if root.is_file() {
        files.push(root.clone());
    } else if root.is_dir() {
        log_files(&root, 2, &mut files);
    } else {
        return Err(format!("no file or folder at {}", root.display()));
    }
    files.sort();
    let mut logs = Vec::new();
    let (mut errors, mut warnings) = (0, 0);
    for f in &files {
        let Ok(bytes) = std::fs::read(f) else { continue };
        if bytes.len() > 256 << 20 {
            continue;
        }
        let r = compile_log::parse_with(&String::from_utf8_lossy(&bytes), &log_rules);
        errors += r.count(compile_log::LogSeverity::Error);
        warnings += r.count(compile_log::LogSeverity::Warning);
        logs.push(json!({
            "file": f.display().to_string(),
            "runs": r.runs.iter().map(|run| json!({
                "tool": run.tool, "runs_in_file": run.runs, "seconds": run.seconds, "previous_seconds": run.previous_seconds,
                "findings": run.findings.iter().take(limit).map(|x| json!({
                    "code": x.code, "also": x.also, "severity": x.severity.id(), "count": x.count, "new": x.new,
                    "example": x.example, "advice": x.advice, "fix": log_fix(&x.example) })).collect::<Vec<_>>(),
                "fixed_since_previous": run.fixed,
                "limits": run.limits.iter().map(|l| json!({ "name": l.name, "used": l.used, "max": l.max, "percent": l.percent })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        }));
    }
    Ok(ToolResult::json(json!({ "files": files.len(), "errors": errors, "warnings": warnings, "logs": logs })))
}

fn tonemap_report(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let r = state.doc.tonemap_report();
    let mut out = json!({
        "controllers": r.controllers, "auto_exposure_min": r.exposure_min, "auto_exposure_max": r.exposure_max,
        "bloom_scale": r.bloom_scale, "tonemap_rate": r.tonemap_rate,
        "issues": r.issues.iter().map(|i| json!({ "code": i.code, "severity": format!("{:?}", i.severity).to_ascii_lowercase(), "message": i.message, "objects": i.objects })).collect::<Vec<_>>(),
    });
    if let Some(p) = bsp_path(state, a)? {
        let f = read_facts(&p, true)?;
        let q = f.percentiles(&[10.0, 50.0, 90.0]);
        let (p10, p50, p90) = (f64::from(q[0]), f64::from(q[1]), f64::from(q[2]));
        out["baked"] = json!({
            "bsp": p.display().to_string(), "hdr": f.hdr, "samples": f.samples.len(),
            "luminance_p10": (p10 * 1000.0).round() / 1000.0, "luminance_median": (p50 * 1000.0).round() / 1000.0,
            "luminance_p90": (p90 * 1000.0).round() / 1000.0,
            "exposure_for_median": ((0.18 / p50.max(1e-4)) * 100.0).round() / 100.0,
            "notes": la::exposure_notes(p10, p50, p90, r.exposure_min, r.exposure_max),
        });
    }
    Ok(ToolResult::json(out))
}

fn glow_options(state: &AppState, a: &super::tools::Args<'_>) -> R<GlowOptions> {
    let mut o = state.doc.light_audit_settings().glow;
    if let Some(t) = a.opt_str("tag_key", MAX_NAME)?.map(str::trim).filter(|t| !t.is_empty()) {
        if t.contains(char::is_whitespace) || t.contains('"') {
            return Err("tag_key must be one word".to_owned());
        }
        o.tag_key = t.to_owned();
    }
    if let Some(v) = a.opt_str("visgroup", MAX_NAME)?.map(str::trim).filter(|t| !t.is_empty()) {
        o.visgroup = v.to_owned();
    }
    if let Some(k) = a.opt_enum("kind", &["sprite", "light"])? {
        o.sprites = k == "sprite";
    }
    if let Some(m) = a.opt_str("material", MAX_PATH)?.map(str::trim).filter(|t| !t.is_empty()) {
        o.sprite_material = m.replace('\\', "/");
    }
    o.sprite_scale = a.opt_f64("scale", 0.01, 16.0)?.unwrap_or(o.sprite_scale);
    o.brightness = a.opt_f64("brightness", 1.0, 2000.0)?.unwrap_or(o.brightness);
    o.min_distance = a.opt_f64("min_distance", 0.0, 1024.0)?.unwrap_or(o.min_distance);
    if let Some(c) = rgb(a, "color")? {
        o.color = c;
    }
    Ok(o)
}

fn glow_sprites(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let o = glow_options(state, a)?;
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    if a.opt_bool("strip")?.unwrap_or(false) {
        let n = state.doc.tagged_entities(&o.tag_key).len();
        if dry {
            return Ok(ToolResult::json(json!({ "dry_run": true, "would_remove": n, "tag_key": o.tag_key })));
        }
        if n == 0 {
            return Ok(ToolResult::json(json!({ "removed": 0, "tag_key": o.tag_key })));
        }
        let removed = edit(state, "glow_sprites", |doc| doc.strip_tagged(&o.tag_key))?;
        return Ok(ToolResult::json(json!({ "removed": removed, "tag_key": o.tag_key })));
    }
    let words: Vec<String> = a.strings("model_words", 64)?.into_iter().map(|w| w.trim().to_ascii_lowercase()).filter(|w| !w.is_empty()).collect();
    let list = shared::glow_suggestions(state, &o, &words);
    let rows: Vec<Value> = list.iter().map(|g| json!({ "prop": g.prop, "model": g.model, "position": [g.position.x.round(), g.position.y.round(), g.position.z.round()] })).collect();
    let mut out = json!({ "suggestions": list.len(), "tag_key": o.tag_key, "visgroup": o.visgroup, "kind": if o.sprites { "sprite" } else { "light" },
        "rt_glow": shared::rt_glow_on(state) });
    if shared::double_glow(state, &o) {
        out["warnings"] = json!([shared::DOUBLE_GLOW_WARNING]);
    }
    if a.opt_bool("apply")?.unwrap_or(false) && dry {
        out["dry_run"] = json!(true);
        out["would_add"] = json!(list.len());
    } else if a.opt_bool("apply")?.unwrap_or(false) && !list.is_empty() {
        let ids = edit(state, "glow_sprites", |doc| doc.add_glows(&list, &o))?;
        out["added"] = json!(ids);
    }
    let (rows, _) = page(rows, a)?;
    out["rows"] = json!(rows);
    Ok(ToolResult::json(out))
}

fn lightmap_topdown(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    use hp_bsp::lighting::{TopdownMode, TopdownOptions, topdown};
    let Some(p) = bsp_path(state, a)? else {
        return Err("no compiled BSP: compile the map or give bsp".to_owned());
    };
    let hdr = a.opt_bool("hdr")?.unwrap_or(true);
    let f = read_facts(&p, hdr)?;
    let mode = if a.opt_enum("mode", &["brightness", "density"])?.as_deref() == Some("density") { TopdownMode::Density } else { TopdownMode::Brightness };
    let opts = TopdownOptions {
        mode,
        size: a.opt_u64("size", 64, 8192)?.unwrap_or(1024) as u32,
        z_min: a.opt_f64("z_min", -65536.0, 65536.0)?.map(|v| v as f32),
        z_max: a.opt_f64("z_max", -65536.0, 65536.0)?.map(|v| v as f32),
        ..TopdownOptions::default()
    };
    let img = topdown(&f, &opts).ok_or("no upward lit face to draw")?;
    let mut rgba = Vec::with_capacity(img.rgb.len() / 3 * 4);
    for px in img.rgb.chunks_exact(3) {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    let png = super::tools::encode_png(img.width, img.height, rgba)?;
    let mode_name = if mode == TopdownMode::Density { "density" } else { "brightness" };
    let out = match a.opt_str("out", MAX_PATH)? {
        Some(o) => local_path(o)?,
        None => {
            let stem = p.file_stem().map_or_else(|| "map".to_owned(), |s| s.to_string_lossy().into_owned());
            let dir = state.doc.path().and_then(Path::parent).map_or_else(std::env::temp_dir, Path::to_path_buf);
            dir.join(format!("{stem}.lightmap-{mode_name}.png"))
        }
    };
    std::fs::write(&out, &png).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(ToolResult::json(json!({
        "path": out.display().to_string(), "bsp": p.display().to_string(), "mode": mode_name, "hdr": f.hdr,
        "width": img.width, "height": img.height, "faces": img.faces,
        "bounds": { "min": img.bounds[0], "max": img.bounds[1] }, "bytes": png.len(),
    })))
}

fn settings_json(s: &la::LightAuditSettings) -> Value {
    let g = &s.glow;
    json!({
        "glow_tag": g.tag_key, "glow_visgroup": g.visgroup, "glow_kind": if g.sprites { "sprite" } else { "light" },
        "glow_material": g.sprite_material, "glow_scale": g.sprite_scale, "glow_color": g.color,
        "glow_brightness": g.brightness, "glow_min_distance": g.min_distance,
        "model_words": if s.model_words.is_empty() { la::default_model_words().iter().map(|w| (*w).to_owned()).collect() } else { s.model_words.clone() },
        "model_words_default": s.model_words.is_empty(),
        "min_scale": s.min_scale, "visgroup_tags": s.check_tags(),
    })
}

fn lighting_audit_settings(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let mut st = if a.opt_bool("reset")?.unwrap_or(false) { la::LightAuditSettings::default() } else { state.doc.light_audit_settings() };
    let word = |k: &str| -> R<Option<String>> {
        match a.opt_str(k, MAX_NAME)?.map(str::trim) {
            None => Ok(None),
            Some(v) if v.is_empty() || v.contains(char::is_whitespace) || v.contains('"') => Err(format!("{k} must be one word")),
            Some(v) => Ok(Some(v.to_owned())),
        }
    };
    if let Some(t) = word("glow_tag")? {
        st.glow.tag_key = t;
    }
    if let Some(v) = a.opt_str("glow_visgroup", MAX_NAME)?.map(str::trim).filter(|v| !v.is_empty()) {
        st.glow.visgroup = v.replace('"', "");
    }
    if let Some(k) = a.opt_enum("glow_kind", &["sprite", "light"])? {
        st.glow.sprites = k == "sprite";
    }
    if let Some(m) = word("glow_material")? {
        st.glow.sprite_material = m.replace('\\', "/");
    }
    if let Some(v) = a.opt_f64("glow_scale", 0.01, 16.0)? {
        st.glow.sprite_scale = v;
    }
    if let Some(c) = rgb(a, "glow_color")? {
        st.glow.color = c;
    }
    if let Some(v) = a.opt_f64("glow_brightness", 1.0, 2000.0)? {
        st.glow.brightness = v;
    }
    if let Some(v) = a.opt_f64("glow_min_distance", 0.0, 1024.0)? {
        st.glow.min_distance = v;
    }
    if a.get("model_words").is_some() {
        st.model_words = a.strings("model_words", 64)?.into_iter().filter_map(|w| { let w = w.trim().to_ascii_lowercase(); (!w.is_empty() && !w.contains(char::is_whitespace)).then_some(w) }).collect();
    }
    if let Some(v) = a.opt_u64("min_scale", 16, 512)? {
        st.min_scale = v as i32;
    }
    if a.get("visgroup_tags").is_some() {
        st.tags = a.strings("visgroup_tags", 32)?.into_iter().filter_map(|w| { let w = w.trim().to_owned(); (!w.is_empty() && !w.contains(char::is_whitespace)).then_some(w) }).collect();
    }
    let changed = edit(state, "lighting_audit_settings", |doc| doc.set_light_audit_settings(&st))?;
    let mut out = settings_json(&state.doc.light_audit_settings());
    out["changed"] = json!(changed);
    Ok(ToolResult::json(out))
}

fn visgroup_check(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let settings = state.doc.light_audit_settings();
    let mut tags = a.strings("tags", 32)?;
    if tags.is_empty() {
        tags = settings.check_tags();
    }
    let fix = a.opt_bool("fix")?.unwrap_or(false);
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    let name = a.opt_str("name", MAX_NAME)?.map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned);
    let rows = state.doc.visgroup_check(&tags);
    let mut out = json!({
        "tags": rows.iter().map(|r| json!({ "tag": r.tag, "count": r.count, "in_visgroup": r.count - r.missing.len(), "missing": r.missing })).collect::<Vec<_>>(),
        "missing": rows.iter().map(|r| r.missing.len()).sum::<usize>(),
    });
    if fix && dry {
        out["dry_run"] = json!(true);
        out["would_add"] = out["missing"].clone();
    } else if fix && rows.iter().any(|r| !r.missing.is_empty()) {
        let name_of = |tag: &str| {
            name.clone().unwrap_or_else(|| if tag == settings.glow.tag_key { settings.glow.visgroup.clone() } else { format!("Tagged: {tag}") })
        };
        out["added"] = json!(edit(state, "visgroup_check", |doc| doc.fix_visgroup_check(&rows, &name_of))?);
    }
    Ok(ToolResult::json(out))
}

const SECTIONS: [&str; 6] = ["fixtures", "switch_groups", "usage", "lightmaps", "glow", "tonemap"];

fn lighting_audit(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let wanted = a.strings("sections", 6)?;
    if let Some(bad) = wanted.iter().find(|s| !SECTIONS.contains(&s.as_str())) {
        return Err(format!("unknown section '{bad}' ({})", SECTIONS.join(", ")));
    }
    let want = |s: &str| wanted.is_empty() || wanted.iter().any(|w| w == s);
    let s = shared::summary(state);
    let mut out = json!({ "window": "show_lighting_audit" });
    if want("fixtures") {
        let audit = crate::dispatch::health::optimize::light_audit(state);
        let mut by_code: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        let mut by_fix: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for f in &audit.findings {
            *by_code.entry(f.code).or_default() += 1;
            if let Some(k) = f.fix {
                *by_fix.entry(k).or_default() += 1;
            }
        }
        out["fixtures"] = json!({
            "tool": "audit_lights", "lights": audit.lights, "fixtures": audit.fixtures,
            "findings": audit.findings.len(), "by_code": by_code, "fixable_by_kind": by_fix,
            "mergeable_pairs": s.merges.len(),
        });
    }
    if want("switch_groups") {
        let c = &s.consistency;
        out["switch_groups"] = json!({
            "tool": "light_consistency", "lights": c.lights, "groups": c.groups, "mismatched": c.mismatches.len(),
            "no_falloff": c.no_falloff.len(), "constant_only": c.constant_only.len(), "black": c.black.len(),
            "bad_cones": c.bad_cones.len(),
            "fixes": { "harmonize": "harmonize switch group: mismatched lights take their group's setup", "falloff": "write the quadratic falloff the compiler assumes" },
        });
    }
    if want("usage") {
        let u = &s.usage;
        out["usage"] = json!({
            "tool": "light_usage", "lights": u.lights, "spots": u.spots, "named_lights": u.named_lights,
            "switchable_names": u.switchable_names, "switchable_limit": u.limit,
            "switchable_level": u.switchable_level().id(),
            "switchable_thresholds": {
                "light_usage_near_above": u.limit * 3 / 4, "audit_lights_warns_above": u.limit * 3 / 4,
                "live_check_error_above": u.limit,
            },
            "switch_groups": u.groups.len(), "styled_unnamed": u.styled_unnamed, "dim": u.dim.len(),
            "expensive": u.expensive.len(), "style_risk": u.style_risk.len(),
            "mergeable_pairs": u.mergeable.len(), "removable_by_merging": u.removable_by_merging(),
        });
    }
    if want("lightmaps") {
        let kinds = crate::dispatch::lighting::material_kinds(state);
        let kind = |m: &str| kinds.get(m).copied().unwrap_or(LightmapKind::Flat);
        let b = state.doc.lightmap_budget(&BudgetOptions { styles: 1, top: 0, visible_only: false, tiny_scale: 4.0 }, &kind);
        out["lightmaps"] = json!({
            "tools": ["lightmap_cost", "suggest_lightmap_scales", "lightmap_topdown"],
            "faces": b.faces, "luxels": b.luxels, "estimated_bytes": b.bytes, "limit_bytes": MAX_MAP_LIGHTING,
            "limit_fraction": (b.fraction() * 10_000.0).round() / 10_000.0, "over_limit": b.over_limit(),
            "tiny_scale_faces": b.tiny_faces,
        });
    }
    if want("glow") {
        let mut g = json!({
            "tool": "glow_sprites", "suggestions": s.glow.len(), "tagged": s.glow_tagged,
            "tag_key": s.glow_options.tag_key, "kind": if s.glow_options.sprites { "sprite" } else { "light" },
            "rt_glow": s.rt_glow,
        });
        if s.double_glow {
            g["warnings"] = json!([shared::DOUBLE_GLOW_WARNING]);
        }
        out["glow"] = g;
    }
    if want("tonemap") {
        let t = &s.tonemap;
        out["tonemap"] = json!({
            "tool": "tonemap_report", "controllers": t.controllers.len(), "issues": t.issues.len(),
            "codes": t.issues.iter().map(|i| i.code).collect::<Vec<_>>(),
        });
    }
    Ok(ToolResult::json(out))
}

fn show_lighting_audit(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let open = a.opt_bool("open")?.unwrap_or(true);
    state.ui.show_lighting_audit = open;
    Ok(ToolResult::json(json!({ "open": open })))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    fn room() -> hp_app::AppState {
        let mut s = hp_app::testing::test_state();
        let sample = hp_editor::optimize::sample::two_rooms();
        s.doc = hp_editor::Document::from_map(hp_vmf::parse(&sample.doc.to_vmf_string()).expect("vmf"));
        s
    }

    #[test]
    fn lightmap_cost_and_scales() {
        let mut s = room();
        let c = ok(&mut s, "lightmap_cost", json!({ "top": 5 }));
        assert!(c["estimated_bytes"].as_u64().unwrap() > 0, "{c}");
        assert!(c["ranking"].as_array().unwrap().len() <= 5);
        assert!(c["calibration"].is_null());
        let r = ok(&mut s, "suggest_lightmap_scales", json!({ "min_scale": 16 }));
        let n = r["suggestions"].as_u64().unwrap();
        if n > 0 {
            let a = ok(&mut s, "suggest_lightmap_scales", json!({ "min_scale": 16, "apply": true, "indices": [0] }));
            assert_eq!(a["applied"], 1, "{a}");
            assert_eq!(s.doc.undo_label().map(str::to_owned), Some("MCP: suggest_lightmap_scales".to_owned()));
        }
    }

    #[test]
    fn lights_tonemap_glow_and_visgroups() {
        let mut s = room();
        let kv = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        for (x, l) in [(0.0, "255 255 255 200"), (32.0, "255 255 255 200"), (64.0, "40 40 255 200")] {
            s.doc.create_point_entity("light", glam::DVec3::new(x, 0.0, 64.0), &[kv("_light", l), kv("targetname", "hall"), kv("_quadratic_attn", "1")]).unwrap();
        }
        s.doc.create_point_entity("prop_static", glam::DVec3::new(900.0, 900.0, 0.0), &[kv("model", "models/props/ceiling_lamp.mdl")]).unwrap();
        s.doc.create_point_entity("env_tonemap_controller", glam::DVec3::ZERO, &[kv("targetname", "tm")]).unwrap();
        let c = ok(&mut s, "light_consistency", json!({}));
        assert_eq!(c["mismatched"], 1, "{c}");
        err(&mut s, "light_consistency", json!({ "kinds": ["paint"] }));
        let f = ok(&mut s, "light_consistency", json!({ "fix": true, "kinds": ["harmonize"] }));
        assert_eq!(f["fixed"], 1, "{f}");
        assert_eq!(s.doc.undo_label().map(str::to_owned), Some("MCP: light_consistency".to_owned()));
        let u = ok(&mut s, "light_usage", json!({}));
        assert_eq!(u["switchable_names"], 1, "{u}");
        let t = ok(&mut s, "tonemap_report", json!({}));
        assert_eq!(t["controllers"].as_array().unwrap().len(), 1, "{t}");
        let g = ok(&mut s, "glow_sprites", json!({ "tag_key": "my_glow", "model_words": ["ceiling_lamp"] }));
        assert_eq!(g["suggestions"], 1, "{g}");
        let g = ok(&mut s, "glow_sprites", json!({ "tag_key": "my_glow", "apply": true, "model_words": ["ceiling_lamp"] }));
        assert_eq!(g["added"].as_array().unwrap().len(), 1, "{g}");
        assert_eq!(s.doc.undo_label().map(str::to_owned), Some("MCP: glow_sprites".to_owned()));
        let v = ok(&mut s, "visgroup_check", json!({ "tags": ["my_glow"] }));
        assert_eq!(v["missing"], 0, "{v}");
        let r = ok(&mut s, "glow_sprites", json!({ "tag_key": "my_glow", "strip": true }));
        assert_eq!(r["removed"], 1, "{r}");
        err(&mut s, "glow_sprites", json!({ "tag_key": "two words" }));
        let d = ok(&mut s, "glow_sprites", json!({ "tag_key": "my_glow", "apply": true, "dry_run": true, "model_words": ["ceiling_lamp"] }));
        assert_eq!(d["would_add"], 1, "{d}");
        let st = ok(&mut s, "lighting_audit_settings", json!({ "glow_tag": "zz_glow", "glow_kind": "light", "min_scale": 64, "model_words": ["lamp"] }));
        assert_eq!(st["changed"], true, "{st}");
        assert_eq!(s.doc.undo_label().map(str::to_owned), Some("MCP: lighting_audit_settings".to_owned()));
        assert_eq!(s.doc.light_audit_settings().glow.tag_key, "zz_glow");
        let g = ok(&mut s, "glow_sprites", json!({ "apply": true }));
        assert_eq!(g["tag_key"], "zz_glow", "{g}");
        assert_eq!(g["kind"], "light");
        assert_eq!(ok(&mut s, "visgroup_check", json!({}))["tags"][0]["tag"], "zz_glow");
        err(&mut s, "lighting_audit_settings", json!({ "glow_tag": "a b" }));
        let r = ok(&mut s, "lighting_audit_settings", json!({ "reset": true }));
        assert_eq!(r["glow_tag"], "hp_glow");
        err(&mut s, "lightmap_topdown", json!({}));
    }

    #[test]
    fn merged_doubles_one_mergeable_list_one_word_list_one_count_and_the_glow_warning() {
        let mut s = hp_app::testing::test_state();
        s.doc = hp_editor::Document::new_empty();
        let kv = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        let a = s.doc.create_point_entity("light", glam::DVec3::new(0.0, 0.0, 64.0), &[kv("_light", "255 255 255 200")]).unwrap();
        let b = s.doc.create_point_entity("light", glam::DVec3::new(8.0, 0.0, 64.0), &[kv("_light", "255 255 255 150")]).unwrap();
        for (i, n) in ["hall", "hall", "door"].iter().enumerate() {
            s.doc.create_point_entity("light", glam::DVec3::new(2000.0 + i as f64 * 700.0, 0.0, 64.0), &[kv("_light", "255 255 255 200"), kv("targetname", n)]).unwrap();
        }
        s.doc.create_point_entity("prop_static", glam::DVec3::new(-3000.0, 0.0, 0.0), &[kv("model", "models/props/wall_sconce01.mdl")]).unwrap();
        s.doc.create_point_entity("prop_static", glam::DVec3::new(-4000.0, 0.0, 0.0), &[kv("model", "models/props_lab/monitor01a.mdl")]).unwrap();

        // Mergeable lights: light_usage lists the ids of audit_lights' light_redundant, under the old key.
        let u = ok(&mut s, "light_usage", json!({}));
        assert_eq!(u["mergeable"], json!([[a, b]]), "{u}");
        assert_eq!((u["mergeable_groups"].as_u64(), u["removable_by_merging"].as_u64()), (Some(1), Some(1)));
        assert_eq!(u["merge_fix"]["tool"], "audit_lights");
        let l = ok(&mut s, "audit_lights", json!({}));
        let redundant: Vec<&serde_json::Value> = l["findings"].as_array().unwrap().iter().filter(|f| f["code"] == "light_redundant").collect();
        assert_eq!(redundant.len(), 1, "{l}");
        let text = redundant[0].to_string();
        assert!(text.contains(&a.to_string()) && text.contains(&b.to_string()), "{text}");
        // One switchable count.
        assert_eq!((u["switchable_names"].as_u64(), u["named_lights"].as_u64()), (Some(2), Some(3)), "{u}");
        assert_eq!(u["switchable_level"], "ok");
        // The fix light_usage names merges them, and the list is empty afterwards.
        let fixed = ok(&mut s, "audit_lights", u["merge_fix"]["arguments"].clone());
        assert_eq!(fixed["fixed"], 2, "one light re-valued, one deleted: {fixed}");
        let u = ok(&mut s, "light_usage", json!({}));
        assert_eq!(u["mergeable"], json!([]), "{u}");
        assert!(u["merge_fix"].is_null());

        // One lamp word list: the sconce is a lamp (upstream's word), the monitor no longer is by default.
        // (CSEET extras: monitors, screens, lit signs and emergency lights glow by default too.)
        let g = ok(&mut s, "glow_sprites", json!({}));
        assert_eq!(g["suggestions"], 2, "{g}");
        let models: Vec<&str> = g["rows"].as_array().unwrap().iter().filter_map(|r| r["model"].as_str()).collect();
        assert!(models.iter().any(|m| m.contains("sconce")) && models.iter().any(|m| m.contains("monitor")), "{models:?}");
        let st = ok(&mut s, "lighting_audit_settings", json!({}));
        assert_eq!(st["model_words_default"], true);
        let words: Vec<&str> = st["model_words"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        assert_eq!(words, hp_editor::light_audit::default_model_words());
        assert!(words.starts_with(&hp_editor::optimize::lights::LAMP_WORDS) && words.contains(&"monitor"));
        let own = ok(&mut s, "glow_sprites", json!({ "model_words": ["monitor"] }));
        assert_eq!(own["suggestions"], 1, "{own}");
        assert!(own["rows"][0]["model"].as_str().unwrap().contains("monitor"));

        // Double glow: no warning until the compile options have -rtglow on.
        assert_eq!(g["rt_glow"], false);
        assert!(g.get("warnings").is_none(), "{g}");
        s.settings.compile.raytracing.on = true;
        s.settings.compile.raytracing.glow = true;
        let g = ok(&mut s, "glow_sprites", json!({}));
        assert_eq!(g["rt_glow"], true);
        assert!(g["warnings"][0].as_str().unwrap().contains("-rtglow"), "{g}");
        let as_lights = ok(&mut s, "glow_sprites", json!({ "kind": "light" }));
        assert!(as_lights.get("warnings").is_none(), "small lights are not a second glow: {as_lights}");

        // The one report and the window.
        let all = ok(&mut s, "lighting_audit", json!({}));
        for section in super::SECTIONS {
            assert!(all[section].is_object(), "{section}: {all}");
        }
        assert_eq!(all["usage"]["switchable_names"], 2);
        assert_eq!(all["glow"]["suggestions"], 2, "the sconce and the monitor (CSEET glow extra)");
        assert!(all["glow"]["warnings"][0].as_str().unwrap().contains("-rtglow"));
        let one = ok(&mut s, "lighting_audit", json!({ "sections": ["tonemap"] }));
        assert!(one["tonemap"].is_object() && one.get("usage").is_none(), "{one}");
        err(&mut s, "lighting_audit", json!({ "sections": ["paint"] }));
        assert!(!s.ui.show_lighting_audit);
        assert_eq!(ok(&mut s, "show_lighting_audit", json!({}))["open"], true);
        assert!(s.ui.show_lighting_audit);
        assert_eq!(ok(&mut s, "show_lighting_audit", json!({ "open": false }))["open"], false);
        assert!(!s.ui.show_lighting_audit);
    }

    #[test]
    fn compile_log_and_topdown_from_files() {
        let mut s = room();
        let dir = std::env::temp_dir().join(format!("hp-lightaudit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("map.log");
        std::fs::write(&log, "vbsp.exe -game x\n**** leaked ****\n1 second elapsed\n").unwrap();
        let r = ok(&mut s, "compile_log_report", json!({ "path": dir.display().to_string() }));
        assert_eq!(r["files"], 1, "{r}");
        assert!(r["errors"].as_u64().unwrap() >= 1, "{r}");
        err(&mut s, "compile_log_report", json!({ "path": dir.join("nothing").display().to_string() }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The sample logs of every compiler go through the MCP tool, and every line the shared rule table
    /// explains has the same code there as in `get_compile_log` and the compile window.
    #[test]
    fn compile_log_report_reads_every_compiler_with_the_shared_rules() {
        use hp_app::AppState;
        use serde_json::Value;
        const SAMPLES: [(&str, &str); 4] = [
            ("valve.log", include_str!("../../../../hp-compile/testdata/compile_logs/valve_vbsp_vvis_vrad.log")),
            ("plusplus.log", include_str!("../../../../hp-compile/testdata/compile_logs/plusplus_appended.log")),
            ("newvrad.log", include_str!("../../../../hp-compile/testdata/compile_logs/newvrad_wrapper.log")),
            ("hammerpro.log", include_str!("../../../../hp-compile/testdata/compile_logs/hammerpro_compiler.log")),
        ];
        let mut s = room();
        let dir = std::env::temp_dir().join(format!("hp-logrules-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let report = |s: &mut AppState, name: &str, text: &str| {
            let path = dir.join(name);
            std::fs::write(&path, text).unwrap();
            ok(s, "compile_log_report", json!({ "path": path.display().to_string() }))
        };
        let run_of = |r: &Value, tool: &str| -> Value {
            r["logs"][0]["runs"].as_array().unwrap().iter().find(|x| x["tool"] == tool).unwrap_or_else(|| panic!("no {tool} run in {r}")).clone()
        };
        let finding = |run: &Value, code: &str| -> Value {
            run["findings"].as_array().unwrap().iter().find(|x| x["code"] == code).unwrap_or_else(|| panic!("no {code} in {run}")).clone()
        };
        let codes = |run: &Value| -> Vec<String> {
            let mut v: Vec<String> = run["findings"].as_array().unwrap().iter().map(|x| x["code"].as_str().unwrap().to_owned()).collect();
            v.sort();
            v
        };

        for (name, text) in SAMPLES {
            let r = report(&mut s, name, text);
            let found: Vec<Value> = r["logs"][0]["runs"].as_array().unwrap().iter().flat_map(|x| x["findings"].as_array().unwrap().clone()).collect();
            for f in &found {
                for key in ["code", "also", "severity", "count", "new", "example", "advice", "fix"] {
                    assert!(f.get(key).is_some(), "{name}: {key} missing in {f}");
                }
                let example = f["example"].as_str().unwrap();
                match hp_compile::knowledge::explain(example) {
                    Some(k) if f["code"] != "limit_near" => {
                        assert_eq!((f["code"].as_str(), f["advice"].as_str()), (Some(k.code), Some(k.english)), "{name}: {example}");
                        assert!(f["fix"]["fix"].is_string(), "{name}: {f}");
                    }
                    _ => assert!(f["fix"].is_null(), "{name}: {f}"),
                }
            }
        }

        let r = report(&mut s, "valve.log", SAMPLES[0].1);
        let tools: Vec<&str> = r["logs"][0]["runs"].as_array().unwrap().iter().map(|x| x["tool"].as_str().unwrap()).collect();
        assert_eq!(tools, ["vbsp", "vvis", "vrad"], "{r}");
        let vbsp = run_of(&r, "vbsp");
        assert_eq!(codes(&vbsp), ["dynamic_prop", "leak", "leak_entity", "missing_material", "missing_model", "overlay_faces"]);
        assert_eq!(finding(&vbsp, "leak")["fix"]["fix"], "load_leak");
        assert!(finding(&vbsp, "leak")["also"].is_null());
        assert_eq!(finding(&vbsp, "leak_entity")["also"], "leak");
        assert_eq!(finding(&vbsp, "overlay_faces")["also"], "limit_overflow");
        assert_eq!(finding(&vbsp, "missing_material")["severity"], "warning");
        assert_eq!(vbsp["seconds"], 1);
        assert!(run_of(&r, "vvis")["findings"].as_array().unwrap().is_empty());
        let vrad = run_of(&r, "vrad");
        assert_eq!(codes(&vrad), ["light_styles", "limit_lighting"]);
        assert_eq!(finding(&vrad, "light_styles")["severity"], "warning");
        assert_eq!(finding(&vrad, "limit_lighting")["also"], "limit_overflow");
        assert_eq!(vrad["seconds"], 184);
        let limits: Vec<&str> = vrad["limits"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(limits, ["entdata", "LDR lightdata"]);

        let r = report(&mut s, "plusplus.log", SAMPLES[1].1);
        let tools: Vec<(&str, u64)> =
            r["logs"][0]["runs"].as_array().unwrap().iter().map(|x| (x["tool"].as_str().unwrap(), x["runs_in_file"].as_u64().unwrap())).collect();
        assert_eq!(tools, [("vbsp", 2), ("vvis", 1), ("vrad", 1)], "{r}");
        let vbsp = run_of(&r, "vbsp");
        assert_eq!(codes(&vbsp), ["entity_in_solid", "surface_extents", "warning_line"]);
        assert_eq!((&vbsp["seconds"], &vbsp["previous_seconds"]), (&json!(4), &json!(9)));
        assert_eq!(finding(&vbsp, "surface_extents")["new"], true);
        assert_eq!(finding(&vbsp, "surface_extents")["also"], "bad_surface_extents");
        assert_eq!(finding(&vbsp, "warning_line")["new"], false);
        let fixed = vbsp["fixed_since_previous"].as_array().unwrap();
        assert!(fixed.len() == 1 && fixed[0].as_str().unwrap().contains("outside the map"), "{vbsp}");
        let vrad = run_of(&r, "vrad");
        assert!(vrad["findings"].as_array().unwrap().is_empty(), "{vrad}");
        assert_eq!(vrad["limits"].as_array().unwrap().len(), 1);

        let r = report(&mut s, "newvrad.log", SAMPLES[2].1);
        assert_eq!(r["logs"][0]["runs"].as_array().unwrap().len(), 1, "{r}");
        let vrad = run_of(&r, "vrad");
        assert_eq!(codes(&vrad), ["error_line", "light_styles"]);
        assert_eq!(vrad["seconds"], 319);
        assert_eq!((&r["errors"], &r["warnings"]), (&json!(1), &json!(1)));

        let r = report(&mut s, "hammerpro.log", SAMPLES[3].1);
        let hp = run_of(&r, "hammerpro");
        assert_eq!(codes(&hp), ["instance_file", "limit_near", "microbrush", "skybox_fallback"]);
        assert_eq!(finding(&hp, "limit_near")["severity"], "warning");
        assert_eq!(finding(&hp, "microbrush")["fix"]["fix"], "go_to_location");
        assert_eq!(hp["limits"][0]["name"], "brushsides");
        assert_eq!(hp["seconds"], 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// Real-map runner (read-only on the inputs): CSEET_LIGHT_VMF (a copy of a map), optional CSEET_LIGHT_BSP,
    /// CSEET_LIGHT_LOG (file or folder) and CSEET_LIGHT_OUT (folder for the PNGs, the JSON and a review VMF with
    /// the glow sprites). `cargo test --release -p hammerpro light_audit_on_vmf -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn light_audit_on_vmf() {
        let Some(vmf) = std::env::var_os("CSEET_LIGHT_VMF").map(std::path::PathBuf::from) else { return };
        let out = std::env::var_os("CSEET_LIGHT_OUT").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&out).unwrap();
        let stem = vmf.file_stem().unwrap().to_string_lossy().to_string();
        let mut s = hp_app::testing::test_state();
        let t = std::time::Instant::now();
        s.doc = hp_editor::Document::from_map(hp_vmf::parse(&std::fs::read_to_string(&vmf).unwrap()).unwrap());
        eprintln!("{stem}: opened in {} ms", t.elapsed().as_millis());
        let bsp = std::env::var("CSEET_LIGHT_BSP").ok();
        let mut all = serde_json::Map::new();
        let mut run = |s: &mut hp_app::AppState, name: &str, args: serde_json::Value| {
            let t = std::time::Instant::now();
            let v = ok(s, name, args);
            eprintln!("{name}: {} ms", t.elapsed().as_millis());
            all.insert(name.to_owned(), v.clone());
            v
        };
        let b = bsp.clone().map_or(json!({}), |p| json!({ "bsp": p }));
        let mut cost_args = b.clone();
        cost_args["top"] = json!(10);
        let c = run(&mut s, "lightmap_cost", cost_args);
        eprintln!("lightmap: {} faces, {} luxels, estimate {} bytes ({:.1}% of limit), calibration {}", c["faces"], c["luxels"], c["estimated_bytes"], c["limit_fraction"].as_f64().unwrap_or(0.0) * 100.0, c["calibration"]);
        let sc = run(&mut s, "suggest_lightmap_scales", json!({ "limit": 5 }));
        eprintln!("coarser scales: {} faces, about {} bytes saved, checked {}", sc["suggestions"], sc["saved_bytes_estimate"], sc["checked"]);
        let sc = run(&mut s, "suggest_lightmap_scales", json!({ "limit": 5, "include_custom": true }));
        eprintln!("coarser scales incl. hand-set: {} faces, about {} bytes saved", sc["suggestions"], sc["saved_bytes_estimate"]);
        let d = run(&mut s, "suggest_lightmap_scales", json!({ "include_custom": true, "apply": true, "dry_run": true, "limit": 1 }));
        eprintln!("dry run: would apply {}", d["would_apply"]);
        let lc = run(&mut s, "light_consistency", json!({ "limit": 20 }));
        eprintln!("consistency: {} lights, {} groups, {} mismatched, {} no falloff, {} constant only, {} black, {} bad cones",
            lc["lights"], lc["groups"], lc["mismatched"], lc["no_falloff"].as_array().unwrap().len(), lc["constant_only"].as_array().unwrap().len(), lc["black"].as_array().unwrap().len(), lc["bad_cones"].as_array().unwrap().len());
        let u = run(&mut s, "light_usage", json!({ "limit": 20 }));
        eprintln!("usage: {} named lights, {} lights ({} spots), {} switchable names of {}, {} switch groups, {} styled unnamed, {} expensive, {} dim, {} mergeable groups ({} removable), {} style-risk spots",
            u["named_lights"], u["lights"], u["spots"], u["switchable_names"], u["switchable_limit"], u["group_count"], u["styled_unnamed"], u["expensive_count"], u["dim_count"], u["mergeable_groups"], u["removable_by_merging"], u["style_risk"].as_array().unwrap().len());
        let tm = run(&mut s, "tonemap_report", b.clone());
        eprintln!("tonemap: {} controllers, min {} max {} bloom {} rate {}, {} issues, baked {}", tm["controllers"].as_array().unwrap().len(), tm["auto_exposure_min"], tm["auto_exposure_max"], tm["bloom_scale"], tm["tonemap_rate"], tm["issues"].as_array().unwrap().len(), tm["baked"]);
        if let Ok(log) = std::env::var("CSEET_LIGHT_LOG") {
            let r = run(&mut s, "compile_log_report", json!({ "path": log }));
            eprintln!("compile logs: {} files, {} errors, {} warnings", r["files"], r["errors"], r["warnings"]);
        }
        let g = run(&mut s, "glow_sprites", json!({ "limit": 10 }));
        eprintln!("glow: {} light-emitting props without a glow", g["suggestions"]);
        let v = run(&mut s, "visgroup_check", json!({}));
        eprintln!("visgroup check (hp_glow): {} missing", v["missing"]);
        let p = s.doc.check_problems(None);
        for code in ["light_group_mismatch", "light_no_falloff", "tonemap_settings", "too_many_named_lights", "lightmap_fine_large"] {
            let hit: Vec<&hp_editor::Problem> = p.iter().filter(|x| x.code == code).collect();
            eprintln!("problem {code}: {} ({} objects)", hit.len(), hit.iter().map(|x| x.objects.len()).sum::<usize>());
        }
        if g["suggestions"].as_u64().unwrap_or(0) > 0 {
            let a = run(&mut s, "glow_sprites", json!({ "apply": true, "limit": 1 }));
            let path = out.join(format!("{stem}.glow-review.vmf"));
            std::fs::write(&path, s.doc.to_vmf_string()).unwrap();
            eprintln!("glow review copy: {} sprites added -> {}", a["added"].as_array().map_or(0, Vec::len), path.display());
        }
        if let Some(p) = &bsp {
            for mode in ["brightness", "density"] {
                let path = out.join(format!("{stem}.lightmap-{mode}.png"));
                let r = run(&mut s, "lightmap_topdown", json!({ "bsp": p, "mode": mode, "size": 2048, "out": path.display().to_string() }));
                eprintln!("top-down {mode}: {} faces, {}x{} -> {}", r["faces"], r["width"], r["height"], r["path"]);
            }
        }
        std::fs::write(out.join(format!("{stem}.lightaudit.json")), serde_json::to_string_pretty(&serde_json::Value::Object(all)).unwrap()).unwrap();
    }
}
