//! CSEET: the audio audit tools (ported from the Map Audit Tool's audio tools, made generic): audio QA, footstep
//! surfaceprops, sound occlusion (sounds heard through walls), soundscape / dsp zoning and doorways, acoustic
//! probes with dsp presets, ambient sound suggestions (one undo step, tagged, in a visgroup), loudness of the
//! mounted sound files and the map's audio audit settings. Reports read the map and the mounted content; every
//! change is one undo step.

use hp_app::AppState;
use hp_app::audio_content::{self as ac, AudioIndex};
use hp_editor::audio_audit::{self as aa, AmbientKind, AudioAuditSettings, AudioContent, OcclusionFix};
use hp_editor::limits::snapshot::MapSnapshot;
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{MAX_NAME, R, edit};

domain! { "audio audit";
    audio_report: Read, "Audio audit summary",
        "Runs every audio check at once and gives the counts: audio QA problems by code, footstep surfaceprop \
        problems, acoustic probes and areas (with their dsp mismatch), probes that hear no soundscape, sounds \
        leaking through walls, zoning suggestions, ambient suggestions and quiet areas. The same numbers as the \
        Audio panel of Map information. Each list has its own tool for the details.",
        { "spacing": number("Probe grid spacing in units (default: the settings, 256).", 64.0, 2048.0) }, [];
    audio_qa: Read, "Audio QA",
        "Checks the map's sounds against the mounted content: ambient_generic with no sound, a missing file or an \
        undefined soundscript name, looped sounds that cannot loop (mp3, wav without a loop marker), 'not looped' \
        wavs that loop, Start Silent with no name, stereo wavs on positional sounds, SourceEntityName naming \
        nothing; env_soundscape names not loaded for this map (the map's soundscapes_<map>.txt and the manifest), \
        missing waves and playsoundscape names of the soundscapes used, env_soundscape_proxy and \
        trigger_soundscape targets, env_soundscape radii overlapping with different soundscapes, sample rates the \
        engine resamples badly, and (geometry) areas where no soundscape plays. Without mounted content only the \
        checks that need none run (mounted false).",
        {
            "geometry": boolean("Also the soundscape gaps from the probe grid (default true)."),
            "codes": strings("Keep only these codes.", 64),
            "limit": limit(), "offset": offset(),
        }, [];
    footstep_check: Read, "Footstep surfaceprops",
        "Walkable faces (facing up, world and detail brushes, displacements) whose material has no $surfaceprop \
        (the engine plays its default footsteps) or one of another family than its name says (a grass texture \
        with a concrete surfaceprop). One row per material with its faces and walkable area, largest first. \
        Needs the mounted content.",
        { "limit": limit(), "offset": offset(), "faces": boolean("List the faces of each material (default false).") }, [];
    acoustic_probes: Read, "Acoustic probes",
        "Samples a probe grid over the walkable space and casts 26 rays per probe: enclosure, roof, room volume, \
        dominant surface, an RT60-like reverb time (Sabine) and the best dsp_room preset (generic, metal, tunnel, \
        chamber, bright, concrete, outside, cavern; small, medium, large). Neighbouring probes of one preset \
        family with a clear line form areas; each area lists its soundscape (the one the engine would pick: \
        nearest in radius with a clear line), that soundscape's dsp and the mismatch (strong: an outdoor dsp in \
        a closed room or a room dsp in the open). Estimates only.",
        {
            "spacing": number("Probe grid spacing in units (default: the settings).", 64.0, 2048.0),
            "include_probes": boolean("Also every probe (default false)."),
            "limit": limit(), "offset": offset(),
        }, [];
    sound_occlusion: Edit, "Sounds heard through walls",
        "Source 2013 hears an ambient_generic by distance only. For every positional ambient_generic, segments go \
        to every probe in its radius and the walls crossed are summed as transmission loss by material \
        (concrete ~30 dB, rock ~35, metal ~22, plaster ~18, wood ~12, glass ~8, fences ~3, plus thickness). A \
        probe leaks when the sound is still loud there (above -12 dB by distance) behind at least leak_db of \
        wall. Each leaking sound gets a fix: lower_radius (to the clear-line reach, when that removes most \
        leaks), split_by_area (Start Silent plus a trigger) or switch_to_soundscape (indoor room tone). apply \
        sets the lowered radii (all lower_radius fixes, or indices) in one undo step.",
        {
            "apply": boolean("Lower the radii of the lower_radius fixes (default false)."),
            "dry_run": boolean("With apply: report what would change without changing anything."),
            "indices": { "type": "array", "items": { "type": "integer", "minimum": 0 }, "maxItems": 100000, "description": "Indices of the leaks to fix (default all lower_radius ones)." },
            "leak_db": number("Wall loss from which a probe leaks (default: the settings, 20).", 3.0, 120.0),
            "limit": limit(), "offset": offset(),
        }, [];
    sound_zoning: Read, "Soundscape and dsp zoning",
        "Zoning suggestions from the acoustic areas: add_soundscape (an area where most probes hear no \
        soundscape, with the dsp preset it sounds like and a radius), change_dsp / change_dsp_strong (the \
        soundscape heard uses the dsp of another kind of room) and portal (a doorway between an indoor and an \
        outdoor area with different soundscapes: an info_target there as a position of the indoor soundscape \
        with a playsoundscape of the outdoor one lets it come through the door). Also every doorway found.",
        {
            "spacing": number("Probe grid spacing in units (default: the settings).", 64.0, 2048.0),
            "limit": limit(), "offset": offset(),
        }, [];
    ambient_suggest: Edit, "Ambient sound suggestions",
        "Finds what should make a sound and has no ambient_generic within its radius: water surfaces, fires \
        (env_fire, fire particles, fire props), machines and buzzing lights (props by model name words). Each \
        suggestion gets a looping sound (the settings' sounds per kind, else a looping wav of the mounted \
        content whose name fits). Quiet areas (no soundscape, no ambient_generic) are listed too and get an \
        env_soundscape of quiet_soundscape when one is set. apply adds them in one undo step, tagged with the \
        tag key (\"1\" and <tag>_kind) and put in the visgroup; strip removes everything carrying the tag. \
        Arguments left out take the map's audio audit settings.",
        {
            "apply": boolean("Add them (default false: list only)."),
            "dry_run": boolean("With apply or strip: report without changing anything."),
            "strip": boolean("Remove every entity carrying the tag key."),
            "kinds": strings("Kinds: water, fire, machine, buzz (default all but the settings' skipped kinds).", 4),
            "tag_key": string("Keyvalue that marks the added entities (default: the settings, hp_ambient)."),
            "visgroup": string("Visgroup of the added entities (default: the settings, Ambient sounds)."),
            "quiet_soundscape": string("Soundscape placed in quiet areas (default: the settings; empty: list only)."),
            "quiet": boolean("Also look for quiet areas (probe grid, default true)."),
            "limit": limit(),
        }, [];
    loudness_report: Read, "Loudness of the sound files",
        "Decodes the map's sound files (used: ambient_generic sounds, their soundscript waves and the waves of the \
        soundscapes used; all: every file under sound/ of the mounted content, up to max_files) and measures \
        peak and RMS in dBFS, duration, rate and channels. Files are compared with the median RMS of their group \
        (music, ambient, ui, voice, sfx): loud / quiet more than 6 dB off, clip (peak above -0.5 dBFS), silent \
        (peak below -60 dBFS). Nothing is changed.",
        {
            "scope": choice("used (default) or all.", &["used", "all"]),
            "max_files": integer("Most files measured (default 300).", 1, 20000),
            "flagged_only": boolean("List only flagged files (default false)."),
            "limit": limit(), "offset": offset(),
        }, [];
    audio_audit_settings: Edit, "Audio audit settings",
        "Reads or changes the map's audio audit settings (kept in the VMF, one undo step): ambient tag key and \
        visgroup, probe spacing and maximum count, leak threshold, sounds per ambient kind, skipped kinds and the \
        soundscape placed in quiet areas. reset puts the defaults back.",
        {
            "ambient_tag": string("Tag key of the added ambient sounds (one word)."),
            "ambient_visgroup": string("Visgroup of the added ambient sounds."),
            "probe_spacing": number("Probe grid spacing in units.", 64.0, 2048.0),
            "max_probes": integer("Most probes (the spacing grows past it).", 100, 50000),
            "leak_db": number("Wall loss from which a sound leaks.", 3.0, 120.0),
            "sounds": { "type": "object", "additionalProperties": { "type": "array", "items": { "type": "string" }, "maxItems": 32 }, "description": "Sounds per kind (water, fire, machine, buzz); an empty list goes back to the mounted content's." },
            "skip_kinds": strings("Ambient kinds never suggested.", 4),
            "quiet_soundscape": string("Soundscape placed in quiet areas (empty: list only)."),
            "reset": boolean("Put every setting back to its default."),
        }, [];
}

const MAX_PATH: usize = 1024;

fn p3(p: glam::DVec3) -> Value {
    json!([p.x.round(), p.y.round(), p.z.round()])
}

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

struct Ctx {
    snap: MapSnapshot,
    k: ac::MaterialKnowledge,
    content: AudioIndex,
    settings: AudioAuditSettings,
}

fn ctx(state: &mut AppState, a: &super::tools::Args<'_>) -> R<Ctx> {
    let snap = MapSnapshot::capture(&state.doc);
    let k = ac::material_knowledge(state, &snap);
    let mut settings = state.doc.audio_audit_settings();
    if let Some(s) = a.opt_f64("spacing", 64.0, 2048.0)? {
        settings.probe_spacing = s;
    }
    if let Some(s) = a.opt_f64("leak_db", 3.0, 120.0)? {
        settings.leak_db = s;
    }
    Ok(Ctx { snap, k, content: AudioIndex::of_state(state), settings })
}

fn issue_json(i: &aa::AudioIssue) -> Value {
    json!({ "severity": format!("{:?}", i.severity).to_ascii_lowercase(), "code": i.code, "message": i.message, "objects": i.objects, "detail": i.detail })
}

fn counts_by<'a>(codes: impl Iterator<Item = &'a str>) -> Value {
    let mut m = std::collections::BTreeMap::<&str, usize>::new();
    for c in codes {
        *m.entry(c).or_default() += 1;
    }
    json!(m)
}

fn area_json(a: &aa::Area) -> Value {
    json!({
        "index": a.index, "probes": a.probes.len(), "center": p3(a.center), "min": p3(a.bounds.min), "max": p3(a.bounds.max),
        "enclosure": r2(a.enclosure), "volume_m3": a.volume_m3.round(), "rt60": r2(a.rt60), "surface": a.surface.id(),
        "family": a.family.id(), "preset": a.preset, "preset_name": aa::preset_name(a.preset),
        "soundscape": a.soundscape.as_ref().map(|s| json!({ "entity": s.0, "name": s.1 })),
        "soundscape_dsp": a.scape_dsp, "mismatch": a.mismatch.id(), "uncovered_probes": a.uncovered, "has_ambient": a.has_ambient,
    })
}

fn leak_json(i: usize, l: &aa::Leak) -> Value {
    let mut v = json!({
        "index": i, "entity": l.source, "sound": l.sound, "position": p3(l.position), "radius": l.radius,
        "probes_in_range": l.in_range, "leaking_probes": l.leaks, "worst_db": l.worst_db.round(),
        "clear_reach": l.clear_reach.round(), "fix": l.fix.id(), "samples": l.samples.iter().map(|p| p3(*p)).collect::<Vec<_>>(),
    });
    if let OcclusionFix::LowerRadius(r) = l.fix {
        v["new_radius"] = json!(r);
    }
    v
}

fn zone_json(z: &aa::ZoneSuggestion) -> Value {
    json!({ "kind": z.kind, "area": z.area, "position": p3(z.position), "radius": z.radius.round(), "dsp": z.dsp, "dsp_name": if z.dsp > 0 { aa::preset_name(z.dsp) } else { String::new() }, "reason": z.reason })
}

fn ambient_json(s: &aa::AmbientSuggestion) -> Value {
    let source = match s.source {
        hp_editor::ObjRef::Entity(id) => json!({ "entity": id }),
        hp_editor::ObjRef::Solid(id) => json!({ "solid": id }),
    };
    json!({ "kind": s.kind.id(), "position": p3(s.position), "source": source, "why": s.why, "sound": s.sound, "radius": s.radius, "volume": s.volume })
}

fn quiet_json(q: &aa::QuietArea) -> Value {
    json!({ "area": q.area, "position": p3(q.position), "probes": q.probes, "radius": q.radius.round(), "dsp": q.dsp, "dsp_name": aa::preset_name(q.dsp) })
}

fn audio_report(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let c = ctx(state, a)?;
    let s = ac::audio_summary(&c.snap, &c.k, &c.content, &c.settings);
    let sev = |x: hp_editor::Severity| s.issues.iter().filter(|i| i.severity == x).count();
    Ok(ToolResult::json(json!({
        "mounted": s.mounted, "soundscripts": s.soundscripts, "soundscapes": s.soundscapes,
        "qa": { "errors": sev(hp_editor::Severity::Error), "warnings": sev(hp_editor::Severity::Warning), "info": sev(hp_editor::Severity::Info), "by_code": counts_by(s.issues.iter().map(|i| i.code)) },
        "footsteps": { "materials": s.footsteps.len(), "faces": s.footsteps.iter().map(|r| r.faces.len()).sum::<usize>(), "by_code": counts_by(s.footsteps.iter().map(|r| r.code)) },
        "probes": s.probes, "spacing": s.spacing, "areas": s.areas.len(),
        "mismatched_areas": s.areas.iter().filter(|x| x.mismatch != aa::Mismatch::None).count(),
        "strong_mismatches": s.areas.iter().filter(|x| x.mismatch == aa::Mismatch::Strong).count(),
        "uncovered_probes": s.uncovered_probes,
        "leaking_sounds": s.leaks.len(), "leak_fixes": counts_by(s.leaks.iter().map(|l| l.fix.id())),
        "zoning": counts_by(s.zoning.iter().map(|z| z.kind)),
        "ambient_suggestions": s.ambient.len(), "ambient_by_kind": counts_by(s.ambient.iter().map(|x| x.kind.id())),
        "quiet_areas": s.quiet.len(), "ms": s.ms,
    })))
}

fn audio_qa(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let c = ctx(state, a)?;
    let mut issues = aa::audio_qa_entities(c.snap.entities.iter().map(|r| &r.entity), &c.content);
    let mut probes = Value::Null;
    if a.opt_bool("geometry")?.unwrap_or(true) {
        let m = aa::acoustic_model(&c.snap, &c.k, &c.content, &c.settings);
        issues.extend(ac::gap_issues(&m));
        probes = json!({ "probes": m.probes.len(), "uncovered": m.heard.iter().filter(|h| h.is_none()).count() });
    }
    let codes = a.strings("codes", 64)?;
    if !codes.is_empty() {
        issues.retain(|i| codes.iter().any(|c| c == i.code));
    }
    let (sc, ss) = c.content.counts();
    let mut out = json!({
        "mounted": c.content.mounted(), "soundscripts": sc, "soundscapes": ss, "total": issues.len(),
        "by_code": counts_by(issues.iter().map(|i| i.code)), "coverage": probes,
    });
    let (rows, _) = page(issues.iter().map(issue_json).collect(), a)?;
    out["issues"] = json!(rows);
    Ok(ToolResult::json(out))
}

fn footstep_check(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let c = ctx(state, a)?;
    let rows = aa::footsteps(&c.snap, &c.k, &c.content);
    let faces = a.opt_bool("faces")?.unwrap_or(false);
    let list: Vec<Value> = rows
        .iter()
        .map(|r| {
            let mut v = json!({ "material": r.material, "code": r.code, "surfaceprop": r.surfaceprop, "expected": r.expected.map(aa::Family::id), "face_count": r.faces.len(), "area": r.area.round() });
            if faces {
                v["faces"] = json!(r.faces.iter().map(|f| json!({ "solid": f.solid, "side": f.side })).collect::<Vec<_>>());
            }
            v
        })
        .collect();
    let mut out = json!({ "mounted": c.content.mounted(), "materials": rows.len(), "by_code": counts_by(rows.iter().map(|r| r.code)) });
    let (list, _) = page(list, a)?;
    out["rows"] = json!(list);
    Ok(ToolResult::json(out))
}

fn acoustic_probes(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let c = ctx(state, a)?;
    let m = aa::acoustic_model(&c.snap, &c.k, &c.content, &c.settings);
    let mut out = json!({
        "probes": m.probes.len(), "spacing": m.spacing, "areas_total": m.areas.len(), "blockers": m.world.blocker_count(),
        "by_preset": counts_by(m.areas.iter().map(|x| x.family.id())),
        "mismatched": m.areas.iter().filter(|x| x.mismatch != aa::Mismatch::None).count(),
    });
    let mut areas: Vec<&aa::Area> = m.areas.iter().collect();
    areas.sort_by(|x, y| y.probes.len().cmp(&x.probes.len()));
    let (rows, _) = page(areas.into_iter().map(area_json).collect(), a)?;
    out["areas"] = json!(rows);
    if a.opt_bool("include_probes")?.unwrap_or(false) {
        out["probe_list"] = json!(m
            .probes
            .iter()
            .zip(&m.area_of)
            .map(|(p, ar)| json!({ "ear": p3(p.ear), "area": ar, "enclosure": r2(p.enclosure), "roof": p.roof, "volume_m3": p.volume_m3.round(), "rt60": r2(p.rt60), "surface": p.surface.id(), "preset": p.preset }))
            .collect::<Vec<_>>());
    }
    Ok(ToolResult::json(out))
}

fn indices(a: &super::tools::Args<'_>, key: &str) -> R<Option<Vec<usize>>> {
    let Some(v) = a.get(key) else { return Ok(None) };
    let arr = v.as_array().ok_or_else(|| format!("{key} must be a list of indices"))?;
    arr.iter().map(|x| x.as_u64().map(|i| i as usize).ok_or_else(|| format!("{key} must be a list of indices"))).collect::<R<Vec<_>>>().map(Some)
}

fn sound_occlusion(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let c = ctx(state, a)?;
    let m = aa::acoustic_model(&c.snap, &c.k, &c.content, &c.settings);
    let leaks = aa::occlusion(&m, c.settings.leak_db);
    let pick = indices(a, "indices")?;
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    let todo: Vec<(u32, f64)> = leaks
        .iter()
        .enumerate()
        .filter(|(i, _)| pick.as_ref().is_none_or(|p| p.contains(i)))
        .filter_map(|(_, l)| if let OcclusionFix::LowerRadius(r) = l.fix { Some((l.source, r)) } else { None })
        .collect();
    let mut out = json!({
        "probes": m.probes.len(), "sounds": m.ambients.len(), "leaking": leaks.len(), "leak_db": c.settings.leak_db,
        "everywhere": m.ambients.iter().filter(|s| s.everywhere).map(|s| s.id).collect::<Vec<_>>(),
        "by_fix": counts_by(leaks.iter().map(|l| l.fix.id())),
    });
    if a.opt_bool("apply")?.unwrap_or(false) {
        if dry {
            out["dry_run"] = json!(true);
            out["would_change"] = json!(todo.iter().map(|(id, r)| json!({ "entity": id, "radius": r })).collect::<Vec<_>>());
        } else if !todo.is_empty() {
            out["changed"] = json!(edit(state, "sound_occlusion", |doc| doc.set_ambient_radii(&todo))?);
        } else {
            out["changed"] = json!(0);
        }
    }
    let (rows, _) = page(leaks.iter().enumerate().map(|(i, l)| leak_json(i, l)).collect(), a)?;
    out["rows"] = json!(rows);
    Ok(ToolResult::json(out))
}

fn sound_zoning(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let c = ctx(state, a)?;
    let m = aa::acoustic_model(&c.snap, &c.k, &c.content, &c.settings);
    let z = aa::zoning(&m);
    let mut out = json!({
        "areas": m.areas.len(), "by_kind": counts_by(z.iter().map(|x| x.kind)),
        "doorways": m.doorways.iter().map(|d| json!({ "position": p3(d.position), "areas": [d.a, d.b], "crossings": d.crossings })).collect::<Vec<_>>(),
    });
    let (rows, _) = page(z.iter().map(zone_json).collect(), a)?;
    out["suggestions"] = json!(rows);
    Ok(ToolResult::json(out))
}

fn ambient_suggest(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let c = ctx(state, a)?;
    let mut st = c.settings.clone();
    if let Some(t) = a.opt_str("tag_key", MAX_NAME)?.map(str::trim).filter(|t| !t.is_empty()) {
        st.ambient_tag = aa::one_word(t).ok_or("tag_key must be one word")?;
    }
    if let Some(v) = a.opt_str("visgroup", MAX_NAME)?.map(str::trim).filter(|t| !t.is_empty()) {
        st.ambient_visgroup = v.replace('"', "");
    }
    if let Some(v) = a.opt_str("quiet_soundscape", MAX_NAME)? {
        st.quiet_soundscape = v.trim().to_owned();
    }
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    if a.opt_bool("strip")?.unwrap_or(false) {
        let n = state.doc.tagged_entities(&st.ambient_tag).len();
        if dry {
            return Ok(ToolResult::json(json!({ "dry_run": true, "would_remove": n, "tag_key": st.ambient_tag })));
        }
        if n == 0 {
            return Ok(ToolResult::json(json!({ "removed": 0, "tag_key": st.ambient_tag })));
        }
        let removed = edit(state, "ambient_suggest", |doc| doc.strip_ambient_sounds(&st.ambient_tag))?;
        return Ok(ToolResult::json(json!({ "removed": removed, "tag_key": st.ambient_tag })));
    }
    let names = a.strings("kinds", 4)?;
    let kinds: Vec<AmbientKind> = if names.is_empty() {
        AmbientKind::ALL.to_vec()
    } else {
        names.iter().map(|n| AmbientKind::parse(n).ok_or_else(|| format!("unknown kind {n} (water, fire, machine, buzz)"))).collect::<R<Vec<_>>>()?
    };
    let list = aa::ambient_suggestions(&c.snap, &c.k, &c.content, &st, &kinds);
    let quiet = if a.opt_bool("quiet")?.unwrap_or(true) {
        aa::quiet_areas(&aa::acoustic_model(&c.snap, &c.k, &c.content, &st))
    } else {
        Vec::new()
    };
    let with_sound = list.iter().filter(|s| s.sound.is_some()).count();
    let quiet_added = if st.quiet_soundscape.is_empty() { 0 } else { quiet.len() };
    let mut out = json!({
        "suggestions": list.len(), "with_sound": with_sound, "without_sound": list.len() - with_sound,
        "by_kind": counts_by(list.iter().map(|s| s.kind.id())), "quiet_areas": quiet.len(),
        "quiet_soundscape": st.quiet_soundscape, "tag_key": st.ambient_tag, "visgroup": st.ambient_visgroup,
    });
    if a.opt_bool("apply")?.unwrap_or(false) {
        if dry {
            out["dry_run"] = json!(true);
            out["would_add"] = json!(with_sound + quiet_added);
        } else if with_sound + quiet_added > 0 {
            let ids = edit(state, "ambient_suggest", |doc| doc.add_ambient_sounds(&list, &quiet, &st.quiet_soundscape, &st.ambient_tag, &st.ambient_visgroup))?;
            out["added"] = json!(ids);
        } else {
            out["added"] = json!([]);
        }
    }
    let (rows, _) = page(list.iter().map(ambient_json).collect(), a)?;
    out["rows"] = json!(rows);
    out["quiet"] = json!(quiet.iter().map(quiet_json).collect::<Vec<_>>());
    Ok(ToolResult::json(out))
}

fn loudness_report(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let content = AudioIndex::of_state(state);
    let Some(fs) = content.fs().cloned() else {
        return Err("no game content is mounted: the loudness report reads the mounted sound files".to_owned());
    };
    let max = a.opt_u64("max_files", 1, 20_000)?.unwrap_or(300) as usize;
    let all = a.opt_enum("scope", &["used", "all"])?.as_deref() == Some("all");
    let mut paths: Vec<String> = if all {
        fs.sounds().iter().map(|s| s.name.to_ascii_lowercase()).filter(|n| n.ends_with(".wav") || n.ends_with(".mp3")).collect()
    } else {
        content.used_sounds(state.doc.scene().entities().values().map(|n| &n.entity)).into_iter().collect()
    };
    let total = paths.len();
    paths.truncate(max);
    let (mut rows, failed) = ac::loudness(&fs, &paths);
    let mut out = json!({
        "scope": if all { "all" } else { "used" }, "files": total, "measured": rows.len(), "skipped": total.saturating_sub(max),
        "failed": failed.iter().map(|(p, e)| json!({ "path": p, "reason": e })).collect::<Vec<_>>(),
        "by_flag": counts_by(rows.iter().flat_map(|r| r.flags.iter().copied())),
    });
    if a.opt_bool("flagged_only")?.unwrap_or(false) {
        rows.retain(|r| !r.flags.is_empty());
    }
    rows.sort_by(|x, y| y.flags.len().cmp(&x.flags.len()).then(x.path.cmp(&y.path)));
    let list: Vec<Value> = rows
        .iter()
        .map(|r| json!({ "path": r.path, "group": r.group, "rate": r.rate, "channels": r.channels, "seconds": r2(r.seconds), "peak_db": r2(r.peak_db), "rms_db": r2(r.rms_db), "vs_group_db": r.vs_group_db, "flags": r.flags }))
        .collect();
    let (list, _) = page(list, a)?;
    out["rows"] = json!(list);
    Ok(ToolResult::json(out))
}

pub(crate) fn settings_json(s: &AudioAuditSettings) -> Value {
    let sounds: serde_json::Map<String, Value> = AmbientKind::ALL.iter().map(|k| (k.id().to_owned(), json!(s.sounds.get(k).cloned().unwrap_or_default()))).collect();
    json!({
        "ambient_tag": s.ambient_tag, "ambient_visgroup": s.ambient_visgroup, "probe_spacing": s.probe_spacing,
        "max_probes": s.max_probes, "leak_db": s.leak_db, "sounds": sounds,
        "skip_kinds": s.skip_kinds.iter().map(|k| k.id()).collect::<Vec<_>>(), "quiet_soundscape": s.quiet_soundscape,
    })
}

fn audio_audit_settings(state: &mut AppState, a: &super::tools::Args<'_>) -> R<ToolResult> {
    let mut st = if a.opt_bool("reset")?.unwrap_or(false) { AudioAuditSettings::default() } else { state.doc.audio_audit_settings() };
    if let Some(t) = a.opt_str("ambient_tag", MAX_NAME)? {
        st.ambient_tag = aa::one_word(t).ok_or("ambient_tag must be one word")?;
    }
    if let Some(v) = a.opt_str("ambient_visgroup", MAX_NAME)?.map(str::trim).filter(|v| !v.is_empty()) {
        st.ambient_visgroup = v.replace('"', "");
    }
    if let Some(v) = a.opt_f64("probe_spacing", 64.0, 2048.0)? {
        st.probe_spacing = v;
    }
    if let Some(v) = a.opt_u64("max_probes", 100, 50_000)? {
        st.max_probes = v as usize;
    }
    if let Some(v) = a.opt_f64("leak_db", 3.0, 120.0)? {
        st.leak_db = v;
    }
    if let Some(v) = a.get("sounds") {
        let obj = v.as_object().ok_or("sounds must be an object of lists")?;
        for (k, list) in obj {
            let kind = AmbientKind::parse(k).ok_or_else(|| format!("unknown kind {k} (water, fire, machine, buzz)"))?;
            let arr = list.as_array().ok_or("sounds must be an object of lists")?;
            let mut l = Vec::new();
            for x in arr.iter().take(32) {
                let s = x.as_str().ok_or("sounds must be strings")?;
                if s.len() > MAX_PATH {
                    return Err("sound path too long".to_owned());
                }
                l.push(aa::one_word(&s.replace('\\', "/")).ok_or("sound paths must have no spaces")?);
            }
            if l.is_empty() {
                st.sounds.remove(&kind);
            } else {
                st.sounds.insert(kind, l);
            }
        }
    }
    if a.get("skip_kinds").is_some() {
        st.skip_kinds = a
            .strings("skip_kinds", 4)?
            .iter()
            .map(|n| AmbientKind::parse(n).ok_or_else(|| format!("unknown kind {n}")))
            .collect::<R<Vec<_>>>()?;
    }
    if let Some(v) = a.opt_str("quiet_soundscape", MAX_NAME)? {
        let v = v.trim();
        st.quiet_soundscape = if v.is_empty() { String::new() } else { aa::one_word(v).ok_or("quiet_soundscape must be one word")? };
    }
    let changed = edit(state, "audio_audit_settings", |doc| doc.set_audio_audit_settings(&st))?;
    let mut out = settings_json(&state.doc.audio_audit_settings());
    out["changed"] = json!(changed);
    Ok(ToolResult::json(out))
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
    fn reports_run_without_content() {
        let mut s = room();
        let kv = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        s.doc.create_point_entity("ambient_generic", glam::DVec3::new(64.0, 64.0, 64.0), &[]).unwrap();
        s.doc.create_point_entity("env_fire", glam::DVec3::new(32.0, 32.0, 16.0), &[]).unwrap();
        s.doc.create_point_entity("trigger_soundscape", glam::DVec3::new(0.0, 0.0, 16.0), &[kv("soundscape", "nobody")]).unwrap();
        let r = ok(&mut s, "audio_report", json!({}));
        assert_eq!(r["mounted"], false, "{r}");
        assert!(r["probes"].as_u64().unwrap() > 0, "{r}");
        assert!(r["qa"]["by_code"]["ambient_no_sound"].as_u64() == Some(1), "{r}");
        let q = ok(&mut s, "audio_qa", json!({ "codes": ["trigger_soundscape_target"] }));
        assert_eq!(q["total"], 1, "{q}");
        let f = ok(&mut s, "footstep_check", json!({}));
        assert_eq!(f["materials"], 0, "{f}");
        let p = ok(&mut s, "acoustic_probes", json!({ "spacing": 128, "include_probes": true }));
        assert!(p["areas_total"].as_u64().unwrap() >= 1, "{p}");
        assert!(!p["probe_list"].as_array().unwrap().is_empty());
        let o = ok(&mut s, "sound_occlusion", json!({ "apply": true, "dry_run": true }));
        assert_eq!(o["dry_run"], true, "{o}");
        let z = ok(&mut s, "sound_zoning", json!({}));
        assert!(z["doorways"].is_array(), "{z}");
        err(&mut s, "loudness_report", json!({}));
        // Ambient: the fire has no sound without content until the settings name one.
        let a = ok(&mut s, "ambient_suggest", json!({ "kinds": ["fire"], "quiet": false }));
        assert_eq!(a["suggestions"], 1, "{a}");
        assert_eq!(a["without_sound"], 1, "{a}");
        err(&mut s, "ambient_suggest", json!({ "kinds": ["thunder"] }));
        let st = ok(&mut s, "audio_audit_settings", json!({ "ambient_tag": "zz_amb", "sounds": { "fire": ["ambient/fire/fire_small_loop1.wav"] }, "skip_kinds": ["buzz"], "leak_db": 25 }));
        assert_eq!(st["changed"], true, "{st}");
        assert_eq!(s.doc.undo_label().map(str::to_owned), Some("MCP: audio_audit_settings".to_owned()));
        err(&mut s, "audio_audit_settings", json!({ "ambient_tag": "a b" }));
        let d = ok(&mut s, "ambient_suggest", json!({ "kinds": ["fire"], "quiet": false, "apply": true, "dry_run": true }));
        assert_eq!(d["would_add"], 1, "{d}");
        let a = ok(&mut s, "ambient_suggest", json!({ "kinds": ["fire"], "quiet": false, "apply": true }));
        assert_eq!(a["added"].as_array().unwrap().len(), 1, "{a}");
        assert_eq!(a["tag_key"], "zz_amb");
        assert_eq!(s.doc.undo_label().map(str::to_owned), Some("MCP: ambient_suggest".to_owned()));
        let r = ok(&mut s, "ambient_suggest", json!({ "strip": true }));
        assert_eq!(r["removed"], 1, "{r}");
        let r = ok(&mut s, "audio_audit_settings", json!({ "reset": true }));
        assert_eq!(r["ambient_tag"], "hp_ambient");
    }

    /// Real-map runner (read-only on the inputs): CSEET_AUDIO_GAME (game folder to mount), optional
    /// CSEET_AUDIO_EXTRA (more game folders, `;`), CSEET_AUDIO_VMFS (copies of maps, `;`) and CSEET_AUDIO_OUT (folder for
    /// the JSON reports and review VMFs with the suggested ambient sounds).
    /// `cargo test --release -p hammerpro audio_audit_on_vmfs -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn audio_audit_on_vmfs() {
        let (Ok(game), Ok(vmfs)) = (std::env::var("CSEET_AUDIO_GAME"), std::env::var("CSEET_AUDIO_VMFS")) else { return };
        let out = std::env::var_os("CSEET_AUDIO_OUT").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&out).unwrap();
        let extra: Vec<std::path::PathBuf> = std::env::var("CSEET_AUDIO_EXTRA").unwrap_or_default().split(';').filter(|s| !s.trim().is_empty()).map(std::path::PathBuf::from).collect();
        let profile = hp_fs::games::GameProfile::from_game_dir(std::path::Path::new(&game), &[]).expect("game");
        let opts = hp_fs::MountOptions { extra_game_dirs: extra, ..hp_fs::MountOptions::default() };
        let fs = hp_fs::GameFs::for_game(&profile, &opts).expect("mount");
        for vmf in vmfs.split(';').filter(|s| !s.trim().is_empty()) {
            let path = std::path::Path::new(vmf);
            let stem = path.file_stem().unwrap().to_string_lossy().to_string();
            let t = std::time::Instant::now();
            let doc = hp_editor::Document::open(path).expect("open");
            let snap = hp_editor::limits::snapshot::MapSnapshot::capture(&doc);
            let k = hp_editor::limits::checks::NoKnowledge;
            let content = hp_app::audio_content::AudioIndex::new(Some(fs.clone()), Some(stem.clone()));
            let settings = doc.audio_audit_settings();
            let s = hp_app::audio_content::audio_summary(&snap, &k, &content, &settings);
            let used = content.used_sounds(snap.entities.iter().map(|r| &r.entity));
            let paths: Vec<String> = used.into_iter().collect();
            let (loud, failed) = hp_app::audio_content::loudness(&fs, &paths);
            let by = |codes: &mut dyn Iterator<Item = &str>| {
                let mut m = std::collections::BTreeMap::<String, usize>::new();
                for c in codes {
                    *m.entry(c.to_owned()).or_default() += 1;
                }
                m
            };
            let qa = by(&mut s.issues.iter().map(|i| i.code));
            let foot = by(&mut s.footsteps.iter().map(|r| r.code));
            let fixes = by(&mut s.leaks.iter().map(|l| l.fix.id()));
            let zon = by(&mut s.zoning.iter().map(|z| z.kind));
            let amb = by(&mut s.ambient.iter().map(|a| a.kind.id()));
            let flags = by(&mut loud.iter().flat_map(|r| r.flags.iter().copied()));
            eprintln!("== {stem} ({} ms total, audit {} ms)", t.elapsed().as_millis(), s.ms);
            eprintln!("content: soundscripts {} soundscapes {}", s.soundscripts, s.soundscapes);
            eprintln!("qa: {} issues {:?}", s.issues.len(), qa);
            eprintln!("footsteps: {} materials, {} faces {:?}", s.footsteps.len(), s.footsteps.iter().map(|r| r.faces.len()).sum::<usize>(), foot);
            eprintln!("probes: {} (spacing {}), areas {}, mismatched {}, strong {}, uncovered probes {}", s.probes, s.spacing, s.areas.len(), s.areas.iter().filter(|a| a.mismatch != hp_editor::audio_audit::Mismatch::None).count(), s.areas.iter().filter(|a| a.mismatch == hp_editor::audio_audit::Mismatch::Strong).count(), s.uncovered_probes);
            eprintln!("occlusion: {} leaking sounds {:?}", s.leaks.len(), fixes);
            eprintln!("zoning: {:?}", zon);
            eprintln!("ambient: {} suggestions ({} with a sound) {:?}, quiet areas {}", s.ambient.len(), s.ambient.iter().filter(|a| a.sound.is_some()).count(), amb, s.quiet.len());
            eprintln!("loudness: {} used files measured, {} failed {:?}", loud.len(), failed.len(), flags);
            let mut live = Vec::new();
            let lk = LiveK(&content);
            hp_editor::limits::checks::check_groups(&snap, &lk, &hp_editor::limits::checks::CheckOptions::default(), &hp_editor::limits::checks::CheckPlan::default(), None)
                .into_iter()
                .filter(|r| r.id == "check_audio" || r.id == "check_footsteps")
                .for_each(|r| live.push((r.id, r.problems.len())));
            eprintln!("live checks: {live:?}");
            let report = json!({
                "map": stem, "issues": s.issues.iter().map(super::issue_json).collect::<Vec<_>>(),
                "footsteps": s.footsteps.iter().map(|r| json!({ "material": r.material, "code": r.code, "surfaceprop": r.surfaceprop, "faces": r.faces.len() })).collect::<Vec<_>>(),
                "areas": s.areas.iter().map(super::area_json).collect::<Vec<_>>(),
                "leaks": s.leaks.iter().enumerate().map(|(i, l)| super::leak_json(i, l)).collect::<Vec<_>>(),
                "zoning": s.zoning.iter().map(super::zone_json).collect::<Vec<_>>(),
                "ambient": s.ambient.iter().map(super::ambient_json).collect::<Vec<_>>(),
                "quiet": s.quiet.iter().map(super::quiet_json).collect::<Vec<_>>(),
                "loudness": loud,
            });
            std::fs::write(out.join(format!("{stem}.audio.json")), serde_json::to_string_pretty(&report).unwrap()).unwrap();
            let mut d2 = doc;
            if s.ambient.iter().any(|a| a.sound.is_some()) {
                let st = d2.audio_audit_settings();
                let n = d2.add_ambient_sounds(&s.ambient, &[], "", &st.ambient_tag, &st.ambient_visgroup).map(|v| v.len()).unwrap_or(0);
                std::fs::write(out.join(format!("{stem}.ambient-review.vmf")), d2.to_vmf_string()).unwrap();
                eprintln!("review copy: {n} ambient_generic added");
            }
        }
    }

    struct LiveK<'a>(&'a hp_app::audio_content::AudioIndex);

    impl hp_editor::limits::checks::CheckKnowledge for LiveK<'_> {
        fn audio(&self) -> Option<&dyn hp_editor::audio_audit::AudioContent> {
            Some(self.0)
        }
    }
}
