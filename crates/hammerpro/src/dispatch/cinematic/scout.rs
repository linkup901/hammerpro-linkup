//! Scouting on the CPU: ground height, rays, occlusion of a subject, camera collisions along a path,
//! landmarks and the validation report. Rays ignore faces the game does not draw (tool textures) and brush
//! entities the game never draws (triggers, areaportals...); props count by their bounds when asked.

use glam::DVec3;
use hp_app::AppState;
use hp_cine::policy;
use hp_editor::{ObjRef, PickOptions};
use hp_geom::Ray;
use serde_json::{Value, json};

pub(crate) const EYE_HEIGHT: f64 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RayHit {
    pub obj: ObjRef,
    pub t: f64,
    pub point: DVec3,
    pub normal: DVec3,
    pub face: Option<usize>,
}

fn solid_visible_class(state: &AppState, o: ObjRef) -> bool {
    let scene = state.doc.scene();
    match o {
        ObjRef::Solid(id) => scene.solid(id).is_some_and(|n| match n.owner {
            hp_editor::Owner::World => true,
            hp_editor::Owner::Entity(e) => scene.entity(e).is_none_or(|en| !policy::is_invisible_brush_class(&en.entity.classname)),
        }),
        ObjRef::Entity(id) => scene.entity(id).is_some_and(|n| {
            let c = n.entity.classname.to_ascii_lowercase();
            n.entity.get("model").is_some_and(|m| m.trim().to_ascii_lowercase().ends_with(".mdl"))
                && (c.starts_with("prop_") || c == "cycler" || c.starts_with("dynamic_"))
        }),
    }
}

/// First visible surface along a ray (tool faces and invisible brush entities skipped).
pub(crate) fn raycast(state: &AppState, origin: DVec3, dir: DVec3, max: f64, props: bool) -> Option<RayHit> {
    raycast_ex(state, origin, dir, max, props, false)
}

/// Like `raycast`; with `mesh` props block by their real model triangles (not their bounds), so paths can pass
/// between branches and leaves.
pub(crate) fn raycast_ex(state: &AppState, origin: DVec3, dir: DVec3, max: f64, props: bool, mesh: bool) -> Option<RayHit> {
    let d = dir.normalize_or(DVec3::ZERO);
    if d == DVec3::ZERO || !origin.is_finite() {
        return None;
    }
    let filter = |o: ObjRef| solid_visible_class(state, o);
    let hidden = |m: &str| policy::is_hidden_material(m) || m.trim().eq_ignore_ascii_case("tools/toolsskybox");
    let opts = PickOptions {
        include_solids: true,
        include_entities: props,
        ignore_hidden: false,
        max_distance: max,
        filter: Some(&filter),
        face_hidden: Some(&hidden),
        entity_ray: None,
    };
    let mesh_ray = crate::dispatch::mcp::tools_place::exact_ray(state);
    let opts = PickOptions {
        entity_ray: (props && mesh).then_some(&mesh_ray as &dyn Fn(&hp_vmf::Entity, &Ray) -> hp_editor::EntityRay),
        ..opts
    };
    let ray = Ray::new(origin, d);
    state
        .doc
        .pick_ray(&ray, &opts, &|e| state.entity_bounds(e))
        .filter(|h| h.t.is_finite() && h.t <= max)
        .map(|h| RayHit { obj: h.obj, t: h.t, point: h.point, normal: h.normal, face: h.face })
}

/// Material of a hit face.
pub(crate) fn hit_material(state: &AppState, h: &RayHit) -> Option<String> {
    let ObjRef::Solid(id) = h.obj else { return None };
    let n = state.doc.scene().solid(id)?;
    n.solid.sides.get(h.face?).map(|s| s.material.clone())
}

/// Ground height under (x, y), casting down from `from_z` (default: above the map). Ground is any surface
/// facing up (normal z > 0.3).
pub(crate) fn ground_at(state: &AppState, x: f64, y: f64, from_z: Option<f64>) -> Option<(f64, RayHit)> {
    let top = from_z.unwrap_or_else(|| map_bounds(state).map_or(16384.0, |(_, max)| max.z + 1.0));
    let mut origin = DVec3::new(x, y, top);
    for _ in 0..8 {
        let h = raycast(state, origin, DVec3::NEG_Z, 65536.0, false)?;
        if h.normal.z > 0.3 {
            return Some((h.point.z, h));
        }
        origin = h.point - DVec3::Z * 1.0;
    }
    None
}

pub(crate) fn map_bounds(state: &AppState) -> Option<(DVec3, DVec3)> {
    let mut min = DVec3::splat(f64::INFINITY);
    let mut max = DVec3::splat(f64::NEG_INFINITY);
    for (_, n) in state.doc.scene().solids() {
        let b = n.geom.aabb;
        if b.min.is_finite() && b.max.is_finite() {
            min = min.min(b.min);
            max = max.max(b.max);
        }
    }
    min.x.is_finite().then_some((min, max))
}

pub(crate) fn obj_json(o: ObjRef) -> Value {
    match o {
        ObjRef::Solid(id) => json!({ "solid": id }),
        ObjRef::Entity(id) => json!({ "entity": id }),
    }
}

/// Is `subject` visible from `eye`? Rays to the point (and to the corners of `extent` when given).
pub(crate) fn visibility(state: &AppState, eye: DVec3, subject: DVec3, extent: Option<(DVec3, DVec3)>, props: bool) -> Value {
    let mut targets = vec![subject];
    if let Some((a, b)) = extent {
        for i in 0..8 {
            targets.push(DVec3::new(
                if i & 1 == 0 { a.x } else { b.x },
                if i & 2 == 0 { a.y } else { b.y },
                if i & 4 == 0 { a.z } else { b.z },
            ));
        }
    }
    let mut blocked = 0;
    let mut first = None;
    for t in &targets {
        let d = *t - eye;
        let len = d.length();
        if len < 1e-6 {
            continue;
        }
        if let Some(h) = raycast(state, eye, d, (len - 2.0).max(0.0), props) {
            blocked += 1;
            first.get_or_insert((h, *t));
        }
    }
    let n = targets.len();
    json!({
        "eye": eye.to_array(),
        "subject": subject.to_array(),
        "rays": n,
        "blocked": blocked,
        "visible_fraction": (n - blocked) as f64 / n as f64,
        "center_visible": first.is_none_or(|(_, t)| t != subject),
        "occluded": blocked == n,
        "first_blocker": first.map(|(h, _)| json!({
            "object": obj_json(h.obj),
            "point": h.point.to_array(),
            "distance": h.t,
            "material": hit_material(state, &h),
        })),
    })
}

/// Camera collisions along a list of timed positions: segments passing through surfaces, and positions
/// closer than `radius` to a surface.
pub(crate) fn check_path(state: &AppState, samples: &[(f64, DVec3)], radius: f64, props: bool, mesh: bool) -> Value {
    let mut hits = Vec::new();
    let mut close = Vec::new();
    let dirs = [DVec3::X, DVec3::NEG_X, DVec3::Y, DVec3::NEG_Y, DVec3::Z, DVec3::NEG_Z];
    for w in samples.windows(2) {
        let ((ta, a), (_, b)) = (w[0], w[1]);
        let d = b - a;
        if d.length() > 1e-6
            && let Some(h) = raycast_ex(state, a, d, d.length(), props, mesh)
        {
            hits.push(json!({ "time": ta, "point": h.point.to_array(), "object": obj_json(h.obj), "material": hit_material(state, &h) }));
        }
    }
    if radius > 0.0 {
        for (t, p) in samples {
            let near = dirs.iter().filter_map(|d| raycast_ex(state, *p, *d, radius, props, mesh)).min_by(|x, y| x.t.total_cmp(&y.t));
            if let Some(h) = near {
                close.push(json!({ "time": t, "position": p.to_array(), "clearance": h.t, "object": obj_json(h.obj) }));
            }
        }
    }
    json!({
        "samples": samples.len(),
        "radius": radius,
        "props": if !props { "ignored" } else if mesh { "model triangles" } else { "bounds" },
        "collisions": hits.len(),
        "too_close": close.len(),
        "ok": hits.is_empty() && close.is_empty(),
        "collision_list": hits.into_iter().take(200).collect::<Vec<_>>(),
        "too_close_list": close.into_iter().take(200).collect::<Vec<_>>(),
    })
}

/// The nearest visible surface within `range` of `p` (26 rays: axes, edges and corners of a cube):
/// its distance and the direction from it towards `p`.
pub(crate) fn nearest_surface(state: &AppState, p: DVec3, range: f64, props: bool, mesh: bool) -> Option<(f64, DVec3)> {
    let mut best: Option<(f64, DVec3)> = None;
    for x in -1i32..=1 {
        for y in -1i32..=1 {
            for z in -1i32..=1 {
                if x == 0 && y == 0 && z == 0 {
                    continue;
                }
                let d = DVec3::new(f64::from(x), f64::from(y), f64::from(z)).normalize();
                if let Some(h) = raycast_ex(state, p, d, range, props, mesh)
                    && best.is_none_or(|b| h.t < b.0)
                {
                    let n = if h.normal.dot(-d) >= 0.0 { h.normal } else { -h.normal };
                    best = Some((h.t, n.normalize_or(-d)));
                }
            }
        }
    }
    best
}

/// Moves a shot's keyframes so its path keeps `clearance` units from surfaces (props by their bounds, or by
/// their model triangles with `mesh`). Keys never move more than `max_move` units.
pub(crate) fn nudge_shot(state: &AppState, shot: &mut hp_cine::Shot, clearance: f64, props: bool, mesh: bool, max_move: f64) -> hp_cine::collide::NudgeReport {
    let near = |p: DVec3| nearest_surface(state, p, clearance * 2.0, props, mesh);
    hp_cine::collide::nudge_path(shot, clearance, &near, 96, 8, max_move)
}

/// Large props, visible brush entities and named entities, biggest first.
pub(crate) fn landmarks(state: &AppState, limit: usize, min_size: f64) -> Value {
    let scene = state.doc.scene();
    let mut list: Vec<(f64, Value)> = Vec::new();
    let mut brush_bounds: std::collections::HashMap<u32, (DVec3, DVec3)> = std::collections::HashMap::new();
    for (_, n) in scene.solids() {
        if let hp_editor::Owner::Entity(e) = n.owner {
            let b = n.geom.aabb;
            let entry = brush_bounds.entry(e).or_insert((b.min, b.max));
            entry.0 = entry.0.min(b.min);
            entry.1 = entry.1.max(b.max);
        }
    }
    for (id, n) in scene.entities() {
        let e = &n.entity;
        let class = e.classname.to_ascii_lowercase();
        let name = e.get("targetname").map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let (kind, bounds) = if let Some(b) = brush_bounds.get(id) {
            if policy::is_invisible_brush_class(&class) && !class.starts_with("trigger_changelevel") {
                continue;
            }
            ("brush_entity", Some(*b))
        } else if e.get("model").is_some_and(|m| m.to_ascii_lowercase().ends_with(".mdl")) {
            ("prop", state.entity_bounds(e).map(|b| (b.min, b.max)))
        } else if name.is_some() || class.starts_with("info_player") || class == "info_landmark" {
            ("named", e.origin().map(|o| (o, o)))
        } else {
            continue;
        };
        let Some((a, b)) = bounds else { continue };
        let size = (b - a).length();
        if kind != "named" && size < min_size {
            continue;
        }
        let score = if kind == "named" { min_size.max(1.0) } else { size };
        list.push((score, json!({
            "entity": id,
            "kind": kind,
            "class": e.classname,
            "name": name,
            "model": e.get("model"),
            "center": ((a + b) * 0.5).to_array(),
            "min": a.to_array(),
            "max": b.to_array(),
            "size": size.round(),
        })));
    }
    list.sort_by(|x, y| y.0.total_cmp(&x.0));
    let total = list.len();
    json!({
        "count": total,
        "bounds": map_bounds(state).map(|(a, b)| json!({ "min": a.to_array(), "max": b.to_array() })),
        "landmarks": list.into_iter().take(limit).map(|x| x.1).collect::<Vec<_>>(),
    })
}

/// The clean-capture validation report: missing materials and models, unresolved instances, objects that
/// would show in a capture although the game never draws them, and editor state that affects captures.
pub(crate) fn validate_scene(state: &AppState) -> Value {
    let scene = state.doc.scene();
    let fs = state.assets.fs();
    let mut materials: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for (_, n) in scene.solids() {
        for s in &n.solid.sides {
            let m = s.material.trim().replace('\\', "/").to_ascii_lowercase();
            if !m.is_empty() && !policy::is_hidden_material(&m) {
                materials.insert(m);
            }
        }
    }
    let mut models: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut leaks = Vec::new();
    let mut instances = Vec::new();
    let map_dir = state.doc.path().and_then(|p| p.parent().map(std::path::Path::to_path_buf));
    let mut brush_mats: std::collections::HashMap<u32, Vec<String>> = std::collections::HashMap::new();
    for (_, n) in scene.solids() {
        if let hp_editor::Owner::Entity(e) = n.owner {
            brush_mats.entry(e).or_default().extend(n.solid.sides.iter().map(|s| s.material.clone()));
        }
    }
    for (id, n) in scene.entities() {
        let e = &n.entity;
        if let Some(m) = e.get("model").map(|m| m.trim().replace('\\', "/").to_ascii_lowercase())
            && m.ends_with(".mdl")
        {
            models.insert(m);
        }
        if let Some(mats) = brush_mats.get(id) {
            let refs: Vec<&str> = mats.iter().map(String::as_str).collect();
            if policy::leaks_into_capture(&e.classname, &refs) {
                leaks.push(json!({ "entity": id, "class": e.classname }));
            }
        }
        if e.classname.eq_ignore_ascii_case("func_instance") {
            let file = e.get("file").unwrap_or("").trim().replace('\\', "/");
            let found = !file.is_empty()
                && map_dir.as_ref().is_some_and(|d| d.ancestors().take(4).any(|a| a.join(&file).is_file()));
            if !found {
                instances.push(json!({ "entity": id, "file": file }));
            }
        }
    }
    let (missing_mats, missing_models): (Vec<String>, Vec<String>) = match fs {
        Some(fs) => (
            materials.iter().filter(|m| !fs.exists(&format!("materials/{m}.vmt"))).cloned().collect(),
            models.iter().filter(|m| !fs.exists(m)).cloned().collect(),
        ),
        None => (Vec::new(), Vec::new()),
    };
    let hidden = scene.solids().keys().filter(|id| !state.doc.is_solid_visible(**id)).count();
    let selected = state.doc.selection().objects.len();
    let mut notes = Vec::new();
    if fs.is_none() {
        notes.push("no game is mounted: materials and models cannot be checked".to_owned());
    }
    if hidden > 0 {
        notes.push(format!("{hidden} solids are hidden in the editor (visgroups or Hide): they are not in captures"));
    }
    if selected > 0 {
        notes.push(format!("{selected} objects are selected: captures draw no selection, nothing to do"));
    }
    if state.doc.is_dirty() {
        notes.push("the map has unsaved changes: the take manifest hashes the file on disk".to_owned());
    }
    json!({
        "ok": missing_mats.is_empty() && missing_models.is_empty() && instances.is_empty() && leaks.is_empty(),
        "materials_checked": materials.len(),
        "models_checked": models.len(),
        "missing_materials": missing_mats,
        "missing_models": missing_models,
        "unresolved_instances": instances,
        "visible_helper_objects": leaks,
        "hidden_solids": hidden,
        "notes": notes,
        "policy": { "hidden": policy::HIDDEN, "kept": policy::KEPT },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(state: &mut AppState, min: [f64; 3], max: [f64; 3]) {
        let p = hp_geom::PrimitiveParams {
            kind: hp_geom::Primitive::Block,
            bounds: hp_geom::Aabb::new(DVec3::from(min), DVec3::from(max)),
            ..Default::default()
        };
        state.doc.create_primitive(&p, hp_editor::Owner::World).expect("block");
    }

    #[test]
    fn ground_rays_visibility_and_path() {
        // Far from anything the test map may hold.
        let o = DVec3::new(20000.0, 20000.0, 0.0);
        let at = |x: f64, y: f64, z: f64| o + DVec3::new(x, y, z);
        let mut s = hp_app::testing::test_state();
        block(&mut s, at(-512.0, -512.0, -16.0).to_array(), at(512.0, 512.0, 0.0).to_array());
        block(&mut s, at(100.0, -64.0, 0.0).to_array(), at(116.0, 64.0, 128.0).to_array());
        let (z, _) = ground_at(&s, o.x, o.y, Some(1000.0)).expect("ground");
        assert!(z.abs() < 1e-6, "{z}");
        let (z, _) = ground_at(&s, o.x + 108.0, o.y, Some(1000.0)).expect("wall top");
        assert!((z - 128.0).abs() < 1e-6);
        let h = raycast(&s, at(0.0, 0.0, 64.0), DVec3::X, 1000.0, false).expect("wall");
        assert!((h.t - 100.0).abs() < 1e-6);
        let v = visibility(&s, at(0.0, 0.0, 64.0), at(300.0, 0.0, 64.0), None, false);
        assert_eq!(v["occluded"], true);
        let v = visibility(&s, at(0.0, 0.0, 64.0), at(0.0, 300.0, 64.0), None, false);
        assert_eq!(v["occluded"], false, "{v}");
        let path = [(0.0, at(0.0, 0.0, 64.0)), (1.0, at(300.0, 0.0, 64.0))];
        assert_eq!(check_path(&s, &path, 0.0, false, false)["collisions"], 1);
        let path = [(0.0, at(0.0, 0.0, 64.0)), (1.0, at(0.0, 300.0, 64.0))];
        let c = check_path(&s, &path, 16.0, false, false);
        assert_eq!((c["collisions"].as_u64(), c["ok"].as_bool()), (Some(0), Some(true)));
        let r = validate_scene(&s);
        assert!(r["materials_checked"].as_u64().unwrap() >= 1);
        assert!(landmarks(&s, 10, 0.0)["bounds"].is_object());
    }
}
