//! CSEET Precision Placement over MCP.

use glam::DVec3;
use hp_app::AppState;
use hp_editor::{FaceRef, ObjRef};
use hp_mcp::protocol::ToolResult;
use hp_shape::contact::{ContactStatus, ReceiverId, ShapeMode, SupportPoint};
use hp_shape::extend::EndStyle;
use serde_json::{Value, json};

use super::place_extend::{self, EndPick, EndReport, ExtendOptions};
use super::place_precise::{self as pp, Command, Measure, Options, UnitReport};
use super::semantic::*;
use super::tools::{Args, Outcome, R, Worker};

const MODES: &[&str] =
    &["auto", "bounding_box", "collision", "render_mesh", "brush_faces", "displacement", "custom_points"];
const COMMANDS: &[&str] = &[
    "make_contact", "remove_intersection", "align", "offset", "embed", "centre", "settle", "balance", "conform",
    "seat", "step", "step_out",
];

domain! { "precision placement";
    contact_report: Read, "Measure contacts",
        "Precision Placement: the exact signed distance (Hammer units, + gap, - depth, never rounded to look \
        better) between objects and every surface within reach, on their real shapes (brush faces, displaced \
        terrain, render mesh). For each object: the contacts, most important first (overlaps from the deepest, \
        then gaps from the smallest) with status (separated, approaching, almost_touching, contact, penetrating, \
        intersecting), the receiver, the normal away from it and the contact area; with supports the distance \
        under every foot (front_left...). collision_overlaps lists places where only the collision model goes in. \
        Tool textures, hidden objects and the 3D skybox room are never receivers.",
        {
            "ids": target_ids(), "solid_ids": target_solid_ids(),
            "together": boolean("Measure the objects as one (default false: each one)."),
            "reach": number("Farthest surface reported (default 64).", 0.0, 1024.0),
            "supports": boolean("Also the distance under every foot (default false)."),
            "down": vec3("Direction of the ground for supports (default 0 0 -1)."),
            "area": boolean("Also the exact area of contact in square units (default true)."),
            "mode": choice("Shapes measured (default auto).", MODES),
            "tolerance": number("Distance that counts as contact (default: the setting, 0.01).", 0.0, 16.0),
            "limit": integer("Most contacts per object (default 8).", 1, 64),
        }, [];
    precise_place: Destructive, "Precision Placement command",
        "Runs one Precision Placement command on objects, in one undo step: make_contact (closes the exact gap \
        to the nearest surface, or moves out of an overlap until it just touches), remove_intersection (outward \
        until clear of everything), align (turns the side that faces the surface flat onto it, keeps the turn \
        around the normal, and touches), offset (keeps a gap of distance), embed (goes in by distance, an \
        intended overlap), centre (centres on the face it is on, along it only), settle (lowers to first \
        contact, or lifts out of the ground), balance (tilts so three feet carry the weight and none is in the \
        ground), conform (turns to the slope under it), seat (best of settle, balance and conform: for lamps, \
        books and gauges on desks and shelves, flat or sloped; it leaves things that hang on a wall or have no \
        surface within 48 units below where they are and says so: use place_object mode against for those), step (moves by delta, for steps below the grid), \
        step_out (distance along the nearest normal). direction goes toward a surface that is not the nearest \
        one. The receiving object never moves. settle, balance, conform and seat handle each object by itself, \
        lowest first, so stacks follow; rests_on says what carries the object, whether it is stable and stands with \
        its whole base, and better_spot the move that would give it a full stand. before and after are measured on the map itself. Brushes stay valid; \
        for brushes keep steps on whole units where you can (vbsp rounds planes).",
        {
            "ids": target_ids(), "solid_ids": target_solid_ids(),
            "command": choice("What to do.", COMMANDS),
            "distance": number("For offset, embed and step_out, in units.", -1024.0, 1024.0),
            "delta": vec3("For step: the move."),
            "direction": vec3("Way toward the surface (default: the nearest surface; down for settle, balance, conform, seat)."),
            "max_distance": number("Farthest surface looked for (default 1024).", 0.1, 65536.0),
            "max_tilt": number("Most degrees balance and seat may tilt (default 45).", 0.0, 90.0),
            "slide": number("seat: may move the object this far sideways to where its whole base stands (default 0: only says better_spot).", 0.0, 64.0),
            "together": boolean("Handle several objects as one rigid object (default false)."),
            "accept_ids": ids("remove_intersection: overlaps with these objects are intended and stay."),
            "mode": choice("Shapes measured (default auto).", MODES),
            "dry_run": boolean("Only answer what would happen (default false)."),
        }, ["command"];
    flush_faces: Destructive, "Make two faces flush",
        "Moves the object of the first face so that both faces lie in one plane (side by side, or face to face \
        when they look at each other). gap keeps a distance. Faces that are not parallel need rotate. One undo \
        step; the object of the second face never moves.",
        {
            "face": faces("The face that moves (one)."),
            "onto": faces("The face that stays (one)."),
            "rotate": boolean("Turn the object when the faces are not parallel (default false)."),
            "gap": number("Distance to keep in front of the second face (default 0).", -1024.0, 1024.0),
            "dry_run": boolean("Only answer the move (default false)."),
        }, ["face", "onto"];
    extend_to_meet: Destructive, "Extend beams to meet a surface",
        "Extends the end of beams (any brush, also turned ones) until it meets the ceiling, platform, wall, \
        slope, terrain or model straight ahead of it: no gap, and no texture stretching, because the long sides \
        keep their planes and texture byte for byte and the texture of the end turns with the end. A flat \
        surface is met exactly (the end takes its plane); an uneven one with the best flat cut pushed in just \
        far enough that no gap is left (depth_after says how far). ends: nearest (default: the end of the long \
        direction closest to a surface that does not touch yet), both, or give direction or face. Ends that \
        already go into a surface stay (an overlap can be intended) unless trim is true. Several brushes at \
        once; an end joined to another selected brush stays. Answers the gap before and after, measured on the \
        map. One undo step.",
        {
            "ids": target_ids(), "solid_ids": target_solid_ids(),
            "ends": choice("Which ends move (default nearest).", &["nearest", "both"]),
            "direction": vec3("Move the end that looks this way."),
            "face": faces("Move this end face (one brush)."),
            "end": choice("match cuts the end to the surface (default), square keeps its angle and pushes it in.", &["match", "square"]),
            "max_distance": number("Farthest surface looked for (default 1024).", 0.1, 65536.0),
            "include_props": boolean("Also meet trees, plants, small and loose props (default false: such ends stay and are listed as skipped)."),
            "trim": boolean("Also cut back ends that go into a surface (default false)."),
            "mode": choice("Shapes met (default auto).", MODES),
            "dry_run": boolean("Only answer what would happen (default false)."),
        }, [];
    contact_inspector: Read, "Inspect all contacts of the map",
        "Map-wide contact inspector: floating and buried props, props that stand on too few feet (unsupported), \
        pictures and boards in the air in front of their wall (wall_gap; fixed against the wall, never dropped), \
        beams that stop just before a surface (beam_gap), brushes (brush_gap) and big modular models (model_gap) \
        that nearly touch, brushes side by side that are not quite in one plane (misaligned), and overlapping \
        coplanar faces that can flicker (coplanar; between world and func_detail only with all_coplanar, because \
        the compiler cuts those itself). Left out unless natural is true: trees, plants and rocks, posts and signs in \
        the ground, loose physics props, and things held by a wall or ceiling. \
        The same model equally high or deep (or a beam joint with the same gap) three times or more, and what is \
        smaller than 1 unit, are one line each in groups, with a count; show_grouped lists them. Tool textures, hidden objects and the 3D skybox room are left out. The \
        places marked as accepted are counted, not listed, unless show_accepted. Runs in the background; on a \
        very big map it can answer running: ask again with rescan false. The list also shows in the Precision Placement panel. Each finding has an index for contact_inspector_fix.",
        {
            "kinds": strings("Only these kinds: floating, buried, unsupported, wall_gap, beam_gap, brush_gap, model_gap, misaligned, coplanar (default all).", 9),
            "max_gap": number("Largest gap between brushes or models reported (default 0.25; floor boards are often laid 0.5 or 1 apart on purpose).", 0.02, 16.0),
            "beam_gap": number("Largest distance a beam may stop short (default 2).", 0.05, 64.0),
            "all_coplanar": boolean("Also coplanar faces of world and detail brushes (default false)."),
            "natural": boolean("Also what is left out as intended: trees, rocks, posts, wall items, repeated heights (default false)."),
            "show_accepted": boolean("List the accepted places too (default false)."),
            "show_grouped": boolean("List the grouped places one by one too (default false)."),
            "rescan": boolean("false lists the last result again when the map did not change, or waits for a run that answered running (default true)."),
            "limit": integer("Most findings listed (default 50).", 1, 500),
            "offset": integer("Skip this many.", 0, 100000),
        }, [];
    contact_inspector_fix: Destructive, "Correct, show or accept a contact finding",
        "Acts on findings of the last contact_inspector run (index as listed): fix corrects them (settle, balance, \
        close the gap, extend the beam, level the lip; coplanar faces have no automatic correction), goto selects \
        the objects and looks at the place, accept marks them as intended for this map (kept in the map's sidecar, \
        not in the VMF), unaccept takes that back. fix is one undo step per finding.",
        {
            "action": choice("What to do.", &["fix", "goto", "accept", "unaccept"]),
            "index": integer("One finding.", 0, 100000),
            "indices": json!({ "type": "array", "items": { "type": "integer", "minimum": 0 }, "maxItems": 500, "description": "Several findings (not for goto)." }),
            "dry_run": boolean("fix: only say whether it can be corrected (default false)."),
        }, ["action"];
    contact_points: Editor, "Custom contact points of a model",
        "Reads or sets the user's own contact points of a model, used by the custom_points mode of the Precision \
        Placement tools: for example the four feet of a lamp or the hook of a sign. Points are in the model's own \
        space (before angles and modelscale), or in world space with an entity id and world true. They are kept in \
        the map's sidecar, not in the VMF. Without points it only reads; an empty list removes them.",
        {
            "model": string("Model path (models/...mdl)."),
            "id": integer("A prop: its model is meant.", 1, i64::from(u32::MAX)),
            "points": json!({ "type": "array", "maxItems": 64, "items": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 }, "description": "The points; empty removes them." }),
            "world": boolean("The points are world positions on the prop id (default false)."),
        }, [];
}

pub(super) fn p3(v: DVec3) -> Value {
    let r = |x: f64| {
        let y = (x * 1e4).round() / 1e4;
        if y == 0.0 { 0.0 } else { y }
    };
    json!([r(v.x), r(v.y), r(v.z)])
}

/// Distances are answered to 1/10000 of a unit.
pub(super) fn r4(x: f64) -> f64 {
    let r = (x * 1e4).round() / 1e4;
    if r == 0.0 { 0.0 } else { r }
}

pub(crate) fn status_id(s: ContactStatus) -> &'static str {
    match s {
        ContactStatus::Separated => "separated",
        ContactStatus::Approaching => "approaching",
        ContactStatus::AlmostTouching => "almost_touching",
        ContactStatus::Contact => "contact",
        ContactStatus::Penetrating => "penetrating",
        ContactStatus::Intersecting => "intersecting",
    }
}

fn measure_json(m: &Measure) -> Value {
    let mut v = json!({
        "receiver": m.id.id(),
        "name": m.name,
        "distance": r4(m.distance),
        "status": status_id(m.status),
        "normal": p3(m.normal),
        "point": p3(m.on_receiver),
    });
    if m.contained {
        v["contained"] = json!(true);
    }
    v
}

pub(super) fn support_json(p: &SupportPoint) -> Value {
    json!({
        "foot": p.name(),
        "point": p3(p.point),
        "distance": p.distance.map(r4),
        "receiver": p.receiver.map(ReceiverId::id),
    })
}

fn unit_json(u: &UnitReport) -> Value {
    let top = |l: &[Measure]| l.iter().take(4).map(measure_json).collect::<Vec<_>>();
    let mut v = json!({
        "ids": u.refs.iter().map(|r| r.id()).collect::<Vec<_>>(),
        "name": u.name,
        "before": top(&u.before),
    });
    match &u.stayed {
        Some(e) => v["stayed"] = json!(e),
        None => {
            v["after"] = json!(top(&u.after));
            v["moved"] = p3(u.moved);
            v["tilt"] = json!(r4(u.tilt));
        }
    }
    if let Some(p) = u.pose {
        v["pose"] = json!(p);
    }
    if let Some(r) = &u.rest {
        v["rests_on"] = json!({
            "names": r.on, "area": r4(r.area), "stable": r.stable, "whole_base": r.whole_base,
            "feet_carried": r.feet_carried, "feet": r.feet, "better_spot": r.better_spot.map(p3),
        });
    }
    if !u.supports.is_empty() {
        v["supports"] = json!(u.supports.iter().map(support_json).collect::<Vec<_>>());
    }
    if !u.collision.is_empty() {
        v["collision_overlaps"] = json!(top(&u.collision));
    }
    v
}

fn mode_of(a: &Args<'_>) -> R<ShapeMode> {
    Ok(a.opt_enum("mode", MODES)?.and_then(|m| ShapeMode::from_id(&m)).unwrap_or_default())
}

fn contact_report(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let refs = targets(state, a)?;
    if refs.is_empty() {
        return Err("give ids or select objects".to_owned());
    }
    let mode = mode_of(a)?;
    let mut o = Options { mode, ..Options::default() };
    if let Some(t) = a.opt_f64("tolerance", 0.0, 16.0)? {
        o.levels.tolerance = t;
    }
    let reach = a.opt_f64("reach", 0.0, 1024.0)?.unwrap_or(64.0);
    let limit = a.opt_u64("limit", 1, 64)?.unwrap_or(8) as usize;
    let area = a.opt_bool("area")?.unwrap_or(true);
    let supports = a.opt_bool("supports")?.unwrap_or(false);
    let down = opt_dir(a, "down")?.unwrap_or(DVec3::NEG_Z);
    let sets: Vec<Vec<ObjRef>> =
        if a.opt_bool("together")?.unwrap_or(false) { vec![refs] } else { refs.iter().map(|r| vec![*r]).collect() };
    if sets.len() > 256 {
        return Err("at most 256 objects per call".to_owned());
    }
    let i = glam::DMat4::IDENTITY;
    let mut out = Vec::new();
    for set in sets {
        let points = if mode == ShapeMode::CustomPoints { super::place_contact::custom_points(state, &set) } else { Vec::new() };
        o.points = points.clone();
        let opts = super::place_contact::ContactOptions { points, reach, travel: 0.0, mode, levels: o.levels, ..Default::default() };
        let ids: Vec<u32> = set.iter().map(|r| r.id()).collect();
        let Some(s) = super::place_contact::contact_scene(state, &set, &opts) else {
            out.push(json!({ "ids": ids, "error": "no geometry" }));
            continue;
        };
        let report = s.probe(&i);
        let list = pp::measures(&s, &i);
        let contacts: Vec<Value> = list
            .iter()
            .zip(&report.contacts)
            .take(limit)
            .map(|(m, c)| {
                let mut v = measure_json(m);
                if area && m.status == ContactStatus::Contact {
                    let x = s.contact_area(&i, c.receiver);
                    v["area"] = json!(r4(x.area));
                }
                v
            })
            .collect();
        let mut v = json!({ "ids": ids, "contacts": contacts, "more": list.len().saturating_sub(limit) });
        if supports {
            let feet = pp::feet_for(state, &set, &s, down, &o);
            v["supports"] = json!(s.supports(&i, &feet, down, reach.max(1.0)).iter().map(support_json).collect::<Vec<_>>());
        }
        if mode == ShapeMode::Auto {
            let c = pp::collision_overlaps(state, &set, &o, &list);
            if !c.is_empty() {
                v["collision_overlaps"] = json!(c.iter().take(4).map(measure_json).collect::<Vec<_>>());
            }
        }
        out.push(v);
    }
    Ok(ToolResult::json(json!({ "mode": mode.id(), "tolerance": o.levels.tolerance, "objects": out })))
}

fn precise_place(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let refs = targets(state, a)?;
    let distance = a.opt_f64("distance", -1024.0, 1024.0)?;
    let delta = a.opt_vec3("delta")?;
    let need = |what: &str| distance.ok_or(format!("{what} needs distance"));
    let cmd = match a.opt_enum("command", COMMANDS)?.as_deref() {
        Some("make_contact") => Command::MakeContact,
        Some("remove_intersection") => Command::RemoveIntersection,
        Some("align") => Command::Align,
        Some("offset") => Command::Offset(need("offset")?),
        Some("embed") => Command::Embed(need("embed")?),
        Some("centre") => Command::Centre,
        Some("settle") => Command::Settle,
        Some("balance") => Command::Balance,
        Some("conform") => Command::Conform,
        Some("seat") => Command::Seat,
        Some("step") => Command::Step(delta.ok_or("step needs delta")?),
        Some("step_out") => Command::StepOut(need("step_out")?),
        _ => return Err("command is required".to_owned()),
    };
    if matches!(cmd, Command::Offset(d) | Command::Embed(d) if d < 0.0) {
        return Err("distance must be 0 or more (offset keeps a gap, embed goes in)".to_owned());
    }
    let accepted = a.ids("accept_ids")?;
    let o = Options {
        dir: opt_dir(a, "direction")?,
        max: a.opt_f64("max_distance", 0.1, 65536.0)?.unwrap_or(1024.0),
        max_tilt: a.opt_f64("max_tilt", 0.0, 90.0)?.unwrap_or(45.0),
        mode: mode_of(a)?,
        accepted: accepted.iter().flat_map(|i| [ReceiverId::Solid(*i), ReceiverId::Entity(*i)]).collect(),
        together: a.opt_bool("together")?.unwrap_or(false),
        slide: a.opt_f64("slide", 0.0, 64.0)?.unwrap_or(0.0),
        ..Options::default()
    };
    let mut o = o;
    if o.mode == ShapeMode::CustomPoints {
        o.points = super::place_contact::custom_points(state, &refs);
        if o.points.is_empty() {
            return Err("the models have no custom contact points; set them with contact_points".to_owned());
        }
    }
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    let done = pp::run(state, &refs, cmd, &o, &super::tools::undo_label("precise_place"), dry)?;
    Ok(ToolResult::json(json!({
        "dry_run": dry,
        "moved": done.iter().filter(|u| u.changed()).count(),
        "objects": done.iter().map(unit_json).collect::<Vec<_>>(),
    })))
}

fn one_face(state: &AppState, a: &Args<'_>, key: &str) -> R<Option<FaceRef>> {
    match opt_faces(&state.doc, a, key)? {
        None => Ok(None),
        Some(l) if l.len() == 1 => Ok(Some(l[0])),
        Some(_) => Err(format!("{key} takes exactly one face")),
    }
}

fn flush_faces(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let face = one_face(state, a, "face")?.ok_or("face is required")?;
    let onto = one_face(state, a, "onto")?.ok_or("onto is required")?;
    let rotate = a.opt_bool("rotate")?.unwrap_or(false);
    let gap = a.opt_f64("gap", -1024.0, 1024.0)?.unwrap_or(0.0);
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    let label = super::tools::undo_label("flush_faces");
    let (moved, left) = pp::flush(state, face, onto, None, rotate, gap, &label, dry)?;
    Ok(ToolResult::json(json!({ "dry_run": dry, "moved": p3(moved), "left": r4(left) })))
}

fn end_json(e: &EndReport, measured: Option<f64>) -> Value {
    let mut v = json!({
        "solid": e.solid,
        "side": e.side,
        "axis": p3(e.axis),
        "extended": r4(e.moved),
        "gap_before": r4(e.gap_before),
        "gap_after": r4(e.gap_after),
        "depth_after": r4(e.depth_after),
        "meets": e.target.id(),
        "meets_name": e.target_name,
        "exact": e.flat,
        "covered": r4(e.covered),
        "texture_stretch": { "before": r4(e.stretch_before), "after": r4(e.stretch) },
    });
    if let Some(m) = measured {
        v["measured"] = json!(r4(m));
    }
    v
}

fn extend_to_meet(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let face = one_face(state, a, "face")?;
    let refs = match face {
        Some(f) if a.get("ids").is_none() && a.get("solid_ids").is_none() => vec![ObjRef::Solid(f.solid)],
        _ => targets(state, a)?,
    };
    let pick = match (face, opt_dir(a, "direction")?, a.opt_enum("ends", &["nearest", "both"])?.as_deref()) {
        (Some(f), None, None) => EndPick::Face(f),
        (None, Some(d), None) => EndPick::Toward(d),
        (None, None, Some("both")) => EndPick::Both,
        (None, None, _) => EndPick::Nearest,
        _ => return Err("give only one of ends, direction and face".to_owned()),
    };
    let o = ExtendOptions {
        pick,
        style: if a.opt_enum("end", &["match", "square"])?.as_deref() == Some("square") {
            EndStyle::Square
        } else {
            EndStyle::Match
        },
        max: a.opt_f64("max_distance", 0.1, 65536.0)?.unwrap_or(1024.0),
        trim: a.opt_bool("trim")?.unwrap_or(false),
        include_props: a.opt_bool("include_props")?.unwrap_or(false),
        mode: mode_of(a)?,
    };
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    let plan = place_extend::plan(state, &refs, &o)?;
    let stayed: Vec<Value> = plan.stayed.iter().map(|(i, e)| json!({ "solid": i, "reason": e })).collect();
    let n = plan.changes.len();
    if n > 0 && !dry {
        let changes = plan.changes;
        super::tools::edit(state, "extend_to_meet", |doc| doc.replace_solid_sides("Extend to meet", changes))?;
    }
    let ends: Vec<Value> = plan
        .ends
        .iter()
        .map(|e| end_json(e, if dry { None } else { place_extend::measured(state, e) }))
        .collect();
    Ok(ToolResult::json(json!({ "dry_run": dry, "changed": n, "ends": ends, "stayed": stayed })))
}

fn finding_json(i: usize, f: &hp_app::runtime::InspectFinding, accepted: bool) -> Value {
    let mut v = json!({
        "index": i,
        "kind": f.kind.id(),
        "ids": f.objects.iter().map(|o| o.id()).collect::<Vec<_>>(),
        "name": f.name,
        "other": f.other,
        "at": p3(f.at),
        "fixable": f.fixable,
    });
    let what = if f.kind == hp_app::runtime::InspectKind::Coplanar { "overlap_area" } else { "distance" };
    v[what] = json!(r4(f.value));
    if f.group.is_some() {
        v["grouped"] = json!(true);
    }
    if accepted {
        v["accepted"] = json!(true);
    }
    v
}

fn list_findings(state: &AppState, show: bool, grouped: bool, offset: usize, limit: usize) -> Value {
    let i = &state.runtime.precision.inspect;
    let ok = super::place_inspect::accepted(state);
    let is_ok = |f: &hp_app::runtime::InspectFinding| ok.contains(&f.key());
    let counts = super::place_inspect::totals(&i.findings);
    let list: Vec<Value> = i
        .findings
        .iter()
        .enumerate()
        .filter(|(_, f)| (show || !is_ok(f)) && (grouped || f.group.is_none()))
        .skip(offset)
        .take(limit)
        .map(|(k, f)| finding_json(k, f, is_ok(f)))
        .collect();
    let groups: Vec<Value> = super::place_inspect::groups(&i.findings)
        .iter()
        .map(|(g, (n, first))| match g {
            hp_app::runtime::InspectGroup::Small => json!({ "why": "up to 1 unit, hard to see", "count": n }),
            hp_app::runtime::InspectGroup::Same { kind, what, .. } => json!({
                "why": "the same every time", "kind": kind.id(), "model": what, "distance": r4(i.findings[*first].value), "count": n }),
        })
        .collect();
    json!({
        "listed": i.findings.iter().filter(|f| f.group.is_none()).count(),
        "groups": groups,
        "found": i.findings.len(),
        "accepted": i.findings.iter().filter(|f| is_ok(f)).count(),
        "by_kind": hp_app::runtime::InspectKind::ALL.iter().filter_map(|k| Some((k.id().to_owned(), json!(counts.get(k)?)))).collect::<serde_json::Map<_, _>>(),
        "map_changed_since": i.serial != Some(state.doc.content_serial()),
        "ms": i.millis,
        "findings": list,
    })
}

fn contact_inspector(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let mut o = super::place_inspect::InspectOptions::default();
    let kinds = a.strings("kinds", 9)?;
    if !kinds.is_empty() {
        o.kinds = kinds
            .iter()
            .map(|k| hp_app::runtime::InspectKind::from_id(k).ok_or(format!("unknown kind {k}")))
            .collect::<R<_>>()?;
    }
    o.max_gap = a.opt_f64("max_gap", 0.02, 16.0)?.unwrap_or(o.max_gap);
    o.beam_gap = a.opt_f64("beam_gap", 0.05, 64.0)?.unwrap_or(o.beam_gap);
    o.all_coplanar = a.opt_bool("all_coplanar")?.unwrap_or(false);
    o.natural = a.opt_bool("natural")?.unwrap_or(false);
    let show = a.opt_bool("show_accepted")?.unwrap_or(false);
    let grouped = a.opt_bool("show_grouped")?.unwrap_or(false);
    let limit = a.opt_u64("limit", 1, 500)?.unwrap_or(50) as usize;
    let offset = a.opt_u64("offset", 0, 100_000)?.unwrap_or(0) as usize;
    let last = state.runtime.precision.inspect.serial;
    let serial = state.doc.content_serial();
    let map = state.doc.path().map(std::path::Path::to_path_buf);
    let rescan = a.opt_bool("rescan")?.unwrap_or(true);
    if !rescan && last == Some(serial) {
        return Ok(ToolResult::json(list_findings(state, show, grouped, offset, limit)).into());
    }
    // A long run that is still going is waited for, not started again.
    let running = LATE.lock().ok().and_then(|mut l| l.take())
        .filter(|l| (!rescan || l.opts == o) && l.serial == serial && l.map == map);
    let late = match running {
        Some(l) => l,
        None => {
            let start = std::time::Instant::now();
            let job = super::place_inspect::prepare(state, o.clone());
            let fs = state.assets.fs().cloned();
            let (tx, rx) = std::sync::mpsc::channel();
            let work = move || {
                let never = std::sync::atomic::AtomicBool::new(false);
                let found = super::place_inspect::run(job, fs.as_ref(), &never).unwrap_or_default();
                let _ = tx.send((found, start.elapsed().as_millis() as u64));
            };
            std::thread::Builder::new()
                .name("mcp-contact-inspector-run".to_owned())
                .spawn(work)
                .map_err(|e| format!("cannot start a worker thread: {e}"))?;
            LateInspect { map, serial, opts: o, rx }
        }
    };
    Ok(Worker::spawn_then("contact_inspector", move || {
        use std::sync::mpsc::RecvTimeoutError;
        match late.rx.recv_timeout(INSPECT_WAIT) {
            Ok((found, ms)) => {
                let apply: super::tools::ApplyFn = Box::new(move |state: &mut AppState| {
                    super::place_inspect::store(state, late.serial, found, ms);
                    Some(ToolResult::json(list_findings(state, show, grouped, offset, limit)))
                });
                (ToolResult::error("contact_inspector: no result"), Some(apply))
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Ok(mut l) = LATE.lock() {
                    *l = Some(late);
                }
                let v = json!({ "running": true, "next": "call contact_inspector again with rescan false for the result" });
                (ToolResult::json(v), None)
            }
            Err(RecvTimeoutError::Disconnected) => {
                (ToolResult::error("contact_inspector: internal error (see the Hammer Pro log)"), None)
            }
        }
    }))
}

/// An inspection that took longer than one call may.
struct LateInspect {
    map: Option<std::path::PathBuf>,
    serial: u64,
    opts: super::place_inspect::InspectOptions,
    rx: std::sync::mpsc::Receiver<(Vec<hp_app::runtime::InspectFinding>, u64)>,
}

static LATE: std::sync::Mutex<Option<LateInspect>> = std::sync::Mutex::new(None);
/// Below the time after which a call is given up.
const INSPECT_WAIT: std::time::Duration = std::time::Duration::from_secs(90);

fn contact_inspector_fix(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let action = a.opt_enum("action", &["fix", "goto", "accept", "unaccept"])?.ok_or("action is required")?;
    let mut list: Vec<usize> = a.opt_u64("index", 0, 100_000)?.map(|i| i as usize).into_iter().collect();
    if let Some(v) = a.get("indices").and_then(Value::as_array) {
        list.extend(v.iter().filter_map(Value::as_u64).map(|i| i as usize));
    }
    if list.is_empty() {
        return Err("give index or indices".to_owned());
    }
    let dry = a.opt_bool("dry_run")?.unwrap_or(false);
    let mut out = Vec::new();
    for i in list {
        let f = state.runtime.precision.inspect.findings.get(i).cloned().ok_or(format!("no finding {i}; run contact_inspector first"))?;
        let done = match action.as_str() {
            "fix" => super::place_inspect::fix(state, &f, &super::tools::undo_label("contact_inspector_fix"), dry),
            "accept" | "unaccept" => {
                super::place_inspect::accept(state, &f.key(), action == "accept");
                Ok(())
            }
            _ => {
                crate::dispatch::precision::go_to(state, i);
                Ok(())
            }
        };
        out.push(match done {
            Ok(()) => json!({ "index": i, "ok": true }),
            Err(e) => json!({ "index": i, "ok": false, "reason": e }),
        });
    }
    Ok(ToolResult::json(json!({ "action": action, "dry_run": dry, "results": out })))
}

fn contact_points(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let id = a.opt_u64("id", 1, u64::from(u32::MAX))?.map(|i| i as u32);
    if a.get("points").is_some_and(|p| !p.is_array()) {
        return Err("points must be a list of [x, y, z]".to_owned());
    }
    a.opt_bool("world")?;
    let model = match (a.opt_str("model", 512)?, id) {
        (Some(m), _) => m.trim().replace('\\', "/").to_ascii_lowercase(),
        (None, Some(id)) => super::place_contact::point_model(state, id).ok_or("this object has no model")?.0,
        (None, None) => {
            let all: hp_app::runtime::ContactPoints = state.sidecar.get();
            return Ok(ToolResult::json(json!({ "models": all.models })));
        }
    };
    let world = a.opt_bool("world")?.unwrap_or(false);
    if let Some(v) = a.get("points") {
        let mut pts: Vec<[f64; 3]> = Vec::new();
        for p in v.as_array().ok_or("points must be a list")? {
            let c: Vec<f64> = p.as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
            let [x, y, z] = c.as_slice() else { return Err("each point needs three numbers".to_owned()) };
            pts.push([*x, *y, *z]);
        }
        if world {
            let id = id.ok_or("world points need id")?;
            let m = super::place_contact::point_model(state, id).ok_or("this object has no model")?.1.inverse();
            for p in &mut pts {
                *p = m.transform_point3(DVec3::from_array(*p)).to_array();
            }
        }
        super::place_contact::set_points(state, &model, pts);
    }
    let all: hp_app::runtime::ContactPoints = state.sidecar.get();
    Ok(ToolResult::json(json!({ "model": model, "points": all.models.get(&model).cloned().unwrap_or_default() })))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    fn block(s: &mut hp_app::AppState, min: [f64; 3], max: [f64; 3]) -> u64 {
        let b = ok(s, "create_primitive", json!({ "min": min, "max": max }));
        b["solid_ids"][0].as_u64().unwrap()
    }

    fn top(s: &hp_app::AppState, id: u64) -> f64 {
        s.doc.scene().solid(id as u32).unwrap().bounds.max.z
    }

    #[test]
    fn a_beam_grows_to_the_ceiling_in_one_undo_step() {
        let mut s = hp_app::testing::test_state();
        let beam = block(&mut s, [0.0, 0.0, 0.0], [8.0, 8.0, 100.0]);
        let ceiling = block(&mut s, [-200.0, -200.0, 121.5], [200.0, 200.0, 140.0]);
        let d = ok(&mut s, "extend_to_meet", json!({ "solid_ids": [beam], "dry_run": true }));
        assert_eq!((d["changed"].clone(), top(&s, beam)), (json!(1), 100.0));
        let r = ok(&mut s, "extend_to_meet", json!({ "solid_ids": [beam] }));
        let e = &r["ends"][0];
        assert_eq!(e["meets"], json!(ceiling));
        assert_eq!((e["gap_before"].as_f64(), e["gap_after"].as_f64()), (Some(21.5), Some(0.0)));
        assert_eq!(e["measured"].as_f64(), Some(0.0));
        assert_eq!(e["texture_stretch"]["after"].as_f64(), Some(1.0));
        assert_eq!(top(&s, beam), 121.5);
        let again = ok(&mut s, "extend_to_meet", json!({ "solid_ids": [beam], "direction": [0, 0, 1] }));
        assert_eq!(again["changed"], 0, "{again}");
        ok(&mut s, "undo", json!({}));
        assert_eq!(top(&s, beam), 100.0);
    }

    #[test]
    fn turned_beams_meet_walls_and_only_from_the_ends_that_have_one() {
        let mut s = hp_app::testing::test_state();
        let beam = block(&mut s, [0.0, 0.0, 0.0], [100.0, 8.0, 8.0]);
        ok(&mut s, "rotate_objects", json!({ "solid_ids": [beam], "axis": "z", "degrees": 23.0 }));
        ok(&mut s, "rotate_objects", json!({ "solid_ids": [beam], "axis": "y", "degrees": -11.0 }));
        block(&mut s, [160.0, -300.0, -300.0], [176.0, 300.0, 300.0]);
        let r = ok(&mut s, "extend_to_meet", json!({ "solid_ids": [beam], "ends": "both" }));
        assert_eq!(r["ends"].as_array().unwrap().len(), 1, "{r}");
        let e = &r["ends"][0];
        assert!(e["exact"].as_bool().unwrap() && e["measured"].as_f64().unwrap().abs() < 0.001, "{e}");
        assert!(e["texture_stretch"]["after"].as_f64().unwrap() <= e["texture_stretch"]["before"].as_f64().unwrap() + 1e-6);
        err(&mut s, "extend_to_meet", json!({ "solid_ids": [beam], "ends": "both", "direction": [1, 0, 0] }));
    }

    #[test]
    fn commands_measure_what_they_did() {
        let mut s = hp_app::testing::test_state();
        // Far from what the test map holds.
        let floor = block(&mut s, [4800.0, -200.0, -16.0], [5200.0, 200.0, 0.0]);
        let b = block(&mut s, [5008.0, 0.0, 3.25], [5040.0, 32.0, 35.25]);
        let r = ok(&mut s, "contact_report", json!({ "solid_ids": [b], "supports": true }));
        let c = &r["objects"][0]["contacts"][0];
        assert_eq!((c["distance"].as_f64(), c["status"].as_str()), (Some(3.25), Some("approaching")), "{r}");
        assert_eq!(c["receiver"], json!(floor));
        assert_eq!(r["objects"][0]["supports"].as_array().unwrap().len(), 4);
        let r = ok(&mut s, "precise_place", json!({ "solid_ids": [b], "command": "make_contact" }));
        assert_eq!(r["objects"][0]["after"][0]["distance"].as_f64(), Some(0.0), "{r}");
        assert_eq!(top(&s, b), 32.0);
        let r = ok(&mut s, "precise_place", json!({ "solid_ids": [b], "command": "embed", "distance": 2 }));
        assert_eq!(r["objects"][0]["after"][0]["distance"].as_f64(), Some(-2.0), "{r}");
        let r = ok(&mut s, "precise_place", json!({ "solid_ids": [b], "command": "remove_intersection", "dry_run": true }));
        assert_eq!(r["moved"], 1);
        assert_eq!(top(&s, b), 30.0);
        let r = ok(&mut s, "precise_place", json!({ "solid_ids": [b], "command": "remove_intersection", "accept_ids": [floor] }));
        assert_eq!(r["moved"], 0);
        ok(&mut s, "precise_place", json!({ "solid_ids": [b], "command": "step", "delta": [0, 0, 0.5] }));
        assert_eq!(top(&s, b), 30.5);
        ok(&mut s, "precise_place", json!({ "solid_ids": [b], "command": "centre" }));
        let n = s.doc.scene().solid(b as u32).unwrap().bounds.center();
        assert_eq!((n.x, n.y), (5000.0, 0.0));
        err(&mut s, "precise_place", json!({ "solid_ids": [b], "command": "embed" }));
        err(&mut s, "precise_place", json!({ "solid_ids": [b], "command": "offset", "distance": -1 }));
    }

    #[test]
    fn best_seat_leaves_a_wall_gauge_on_its_wall() {
        use hp_shape::{ModelShape, TriMesh};
        let mut s = hp_app::testing::test_state();
        block(&mut s, [4800.0, -200.0, -16.0], [5200.0, 200.0, 0.0]);
        block(&mut s, [4800.0, 100.0, 0.0], [5200.0, 116.0, 128.0]);
        let gauge = "models/test/precise_wall_gauge.mdl";
        let mesh = TriMesh::convex_box(glam::DVec3::new(-6.0, -3.0, -6.0), glam::DVec3::new(6.0, 0.0, 6.0), 0);
        super::super::place_world::pin_shape(gauge, 0, ModelShape { path: gauge.to_owned(), render: mesh, ..ModelShape::default() });
        let mut make = |origin: [f64; 3]| {
            let e = ok(&mut s, "create_entity", json!({ "classname": "prop_static", "origin": origin, "keyvalues": { "model": gauge } }));
            e["id"].as_u64().unwrap()
        };
        let hung = make([5000.0, 100.0, 40.0]);
        let high = make([5000.0, 0.0, 90.0]);
        let low = make([5100.0, 0.0, 20.0]);
        for (id, word) in [(hung, "hangs on a wall"), (high, "too far")] {
            let r = ok(&mut s, "precise_place", json!({ "ids": [id], "command": "seat" }));
            assert_eq!(r["moved"], 0, "{r}");
            let why = r["objects"][0]["stayed"].as_str().unwrap();
            assert!(why.contains(word) && why.contains("Place against wall"), "{why}");
        }
        let r = ok(&mut s, "precise_place", json!({ "ids": [low], "command": "seat" }));
        let rest = &r["objects"][0]["rests_on"];
        assert_eq!((rest["stable"].clone(), rest["whole_base"].clone()), (json!(true), json!(true)), "{r}");
        // Settle is the plain drop and still does what it is told.
        let r = ok(&mut s, "precise_place", json!({ "ids": [high], "command": "settle", "dry_run": true }));
        assert_eq!(r["moved"], 1);
    }

    #[test]
    fn beams_do_not_grow_to_trees() {
        use hp_shape::{ModelShape, TriMesh};
        let mut s = hp_app::testing::test_state();
        let beam = block(&mut s, [5000.0, 0.0, 0.0], [5100.0, 8.0, 8.0]);
        let tree = "models/test/precise_tree_pine.mdl";
        let mesh = TriMesh::convex_box(glam::DVec3::new(-20.0, -20.0, -50.0), glam::DVec3::new(20.0, 20.0, 300.0), 0);
        super::super::place_world::pin_shape(tree, 0, ModelShape { path: tree.to_owned(), render: mesh, ..ModelShape::default() });
        ok(&mut s, "create_entity", json!({ "classname": "prop_static", "origin": [5150, 0, 0], "keyvalues": { "model": tree } }));
        block(&mut s, [5300.0, -100.0, -100.0], [5316.0, 100.0, 100.0]);
        let args = json!({ "solid_ids": [beam], "direction": [1, 0, 0] });
        let r = ok(&mut s, "extend_to_meet", args.clone());
        assert_eq!(r["changed"], 0);
        assert!(r["stayed"][0]["reason"].as_str().unwrap().starts_with("skipped: "), "{r}");
        let mut with = args;
        with["include_props"] = json!(true);
        let r = ok(&mut s, "extend_to_meet", with);
        assert_eq!((r["changed"].clone(), r["ends"][0]["extended"].as_f64()), (json!(1), Some(30.0)), "{r}");
    }

    #[test]
    fn faces_become_flush() {
        let mut s = hp_app::testing::test_state();
        let a = block(&mut s, [0.0, 0.0, 0.0], [32.0, 32.0, 30.0]);
        let b = block(&mut s, [64.0, 0.0, 0.0], [96.0, 32.0, 41.0]);
        let up = |s: &hp_app::AppState, id: u64| {
            let n = s.doc.scene().solid(id as u32).unwrap();
            n.geom.faces.iter().find(|f| f.plane.normal.z > 0.9).unwrap().side_index
        };
        let (fa, fb) = (up(&s, a), up(&s, b));
        let args = json!({ "face": [{ "solid": a, "side": fa }], "onto": [{ "solid": b, "side": fb }] });
        let r = ok(&mut s, "flush_faces", args.clone());
        assert_eq!(r["left"].as_f64(), Some(0.0));
        assert_eq!((top(&s, a), top(&s, b)), (41.0, 41.0));
        err(&mut s, "flush_faces", args);
    }
}
