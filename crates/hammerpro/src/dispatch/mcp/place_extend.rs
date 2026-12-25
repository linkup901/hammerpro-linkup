//! CSEET Precision Placement: "Extend to meet". Extends the end of a beam (any brush, turned
//! or not) to the ceiling, platform, wall, terrain or model ahead of it, with no gap and no
//! texture stretching.

use glam::DVec3;
use hp_app::AppState;
use hp_editor::{FaceRef, ObjRef};
use hp_geom::{Aabb, SolidGeom};
use hp_shape::contact::{ReceiverId, ReceiverKind, ShapeMode};
use hp_shape::extend::{self as ext, BeamEnd, EndStyle, Target};
use hp_vmf::Side;

use super::place_contact::{ContactOptions, contact_scene};

/// Which ends of a beam move.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum EndPick {
    /// The end of the long direction that is nearest to a surface but does not touch it.
    #[default]
    Nearest,
    /// Both ends of the long direction.
    Both,
    /// The end that looks this way most (any of the brush's directions).
    Toward(DVec3),
    /// This face.
    Face(FaceRef),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ExtendOptions {
    pub(crate) pick: EndPick,
    pub(crate) style: EndStyle,
    /// Farthest surface looked for.
    pub(crate) max: f64,
    /// Also cut back ends that already go into a surface.
    pub(crate) trim: bool,
    /// Also meet trees, plants, small and loose props.
    pub(crate) include_props: bool,
    pub(crate) mode: ShapeMode,
}

impl Default for ExtendOptions {
    fn default() -> Self {
        Self { pick: EndPick::Nearest, style: EndStyle::Match, max: 1024.0, trim: false, include_props: false, mode: ShapeMode::Auto }
    }
}

/// What happened (or would happen) to one end.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EndReport {
    pub(crate) solid: u32,
    pub(crate) side: usize,
    pub(crate) axis: DVec3,
    /// How far the end moved along the beam, at its centre (- is shorter).
    pub(crate) moved: f64,
    /// Largest gap between the end and the surface before.
    pub(crate) gap_before: f64,
    pub(crate) gap_after: f64,
    /// Deepest part inside the surface after (an uneven surface cannot be met without).
    pub(crate) depth_after: f64,
    pub(crate) target: ReceiverId,
    pub(crate) target_kind: ReceiverKind,
    pub(crate) target_face: u32,
    pub(crate) target_name: String,
    /// The end lies exactly on one flat face.
    pub(crate) flat: bool,
    /// Part of the end that has a surface ahead, 0 to 1.
    pub(crate) covered: f64,
    /// Largest texture stretch on the brush, 1 is none.
    pub(crate) stretch_before: f64,
    pub(crate) stretch: f64,
    /// Outline of the new end (for the preview).
    pub(crate) outline: Vec<DVec3>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ExtendPlan {
    pub(crate) changes: Vec<(u32, Vec<Side>)>,
    pub(crate) ends: Vec<EndReport>,
    /// Brushes that stay, with the reason.
    pub(crate) stayed: Vec<(u32, String)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Prop {
    /// A model a beam may end at.
    Solid,
    /// Something a beam should not be built against: trees, small and loose things.
    Skip,
    /// Grass and leaves: a beam goes on through them.
    Through,
}

/// Trees, plants, rocks and forest debris: embedded, leaning and crossing on purpose.
pub(super) fn natural(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [
        "tree", "pine", "birch", "spruce", "bush", "shrub", "branch", "foliage", "plant", "hedge", "trunk", "grass", "fern",
        "leaf", "leaves", "ivy", "bramble", "cattail", "reed", "flower", "weed", "moss", "vine", "rock", "stone_", "boulder",
        "cliff", "driftwood", "stump", "root", "log_", "twig", "stick", "mushroom", "debris", "rubble", "gravel",
        "sapling", "tuft", "heather", "scrub", "litter", "coral", "seaweed", "nature", "hills",
    ]
    .iter()
    .any(|w| n.contains(w))
}

/// Doors, lifts, buttons and trains, by class name (or a label that starts with it): nothing
/// is built against what moves away.
pub(super) fn moving(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    [
        "func_door", "func_movelinear", "func_rot", "func_button", "func_tr", "func_plat", "func_physbox", "momentary_",
        "func_tank", "func_pendulum", "func_breakable",
    ]
    .iter()
    .any(|w| c.starts_with(w))
}

fn prop_role(name: &str, size: f64) -> Prop {
    let n = name.to_ascii_lowercase();
    let has = |l: &[&str]| l.iter().any(|w| n.contains(w));
    if has(&["grass", "fern", "leaf", "leaves", "ivy", "bramble", "cattail", "reed", "flower", "weed", "moss", "vine"]) {
        Prop::Through
    } else if has(&["tree", "pine", "birch", "spruce", "bush", "shrub", "branch", "foliage", "plant", "hedge", "trunk"])
        || has(&["prop_physics", "prop_ragdoll", "item_", "weapon_", "npc_"])
        || size < 48.0
    {
        Prop::Skip
    } else {
        Prop::Solid
    }
}

struct Beam<'a> {
    id: u32,
    sides: &'a [Side],
    geom: &'a SolidGeom,
}

/// Works out the new brushes. The map is not changed.
pub(crate) fn plan(state: &AppState, objs: &[ObjRef], opts: &ExtendOptions) -> Result<ExtendPlan, String> {
    let scene = state.doc.scene();
    let ids = scene.expand_solids(objs);
    if ids.is_empty() {
        return Err("select a brush to extend; a model cannot get longer (use Make contact to move it)".to_owned());
    }
    if ids.len() > 256 {
        return Err("at most 256 brushes at once".to_owned());
    }
    let mut out = ExtendPlan::default();
    for id in &ids {
        let Some(n) = scene.solid(*id) else { continue };
        if n.solid.sides.iter().any(|s| s.disp.is_some()) {
            out.stayed.push((*id, "it is a displacement".to_owned()));
            continue;
        }
        let beam = Beam { id: *id, sides: &n.solid.sides, geom: &n.geom };
        match plan_beam(state, objs, &ids, &beam, opts) {
            Ok((sides, ends)) => {
                out.changes.push((*id, sides));
                out.ends.extend(ends);
            }
            Err(e) => out.stayed.push((*id, e)),
        }
    }
    Ok(out)
}

fn pick_ends(beam: &Beam, pick: &EndPick) -> Result<Vec<BeamEnd>, String> {
    let ends = ext::beam_ends(beam.geom);
    let none = || "it has no end with parallel edges to extend along".to_owned();
    match pick {
        EndPick::Face(f) => {
            if f.solid != beam.id {
                return Err("the chosen face belongs to another brush".to_owned());
            }
            ends.into_iter().find(|e| e.side == f.side).map(|e| vec![e]).ok_or_else(none)
        }
        EndPick::Toward(d) => {
            let d = d.normalize_or(DVec3::Z);
            ends.into_iter()
                .max_by(|a, b| a.axis.dot(d).total_cmp(&b.axis.dot(d)))
                .filter(|e| e.axis.dot(d) > 0.3)
                .map(|e| vec![e])
                .ok_or_else(none)
        }
        EndPick::Nearest | EndPick::Both => {
            let long = ends.first().ok_or_else(none)?.axis;
            Ok(ends.into_iter().filter(|e| e.axis.dot(long).abs() > 0.9999).collect())
        }
    }
}

struct Found {
    end: BeamEnd,
    sides: Vec<Side>,
    report: EndReport,
}

fn plan_beam(
    state: &AppState,
    objs: &[ObjRef],
    all: &[u32],
    beam: &Beam,
    opts: &ExtendOptions,
) -> Result<(Vec<Side>, Vec<EndReport>), String> {
    let ends = pick_ends(beam, &opts.pick)?;
    let mut found: Vec<Found> = Vec::new();
    let mut why = String::new();
    for end in ends {
        match plan_one(state, objs, all, beam, beam.sides, beam.geom, end, opts) {
            Ok(f) => found.push(f),
            Err(e) if why.is_empty() => why = e,
            Err(e) if !why.contains(&e) => why = format!("{why}; other end: {e}"),
            Err(_) => {}
        }
    }
    if opts.pick != EndPick::Both {
        found.sort_by(|a, b| a.report.moved.abs().total_cmp(&b.report.moved.abs()));
        found.truncate(1);
    }
    let first = match found.len() {
        0 => return Err(why),
        _ => found.remove(0),
    };
    let mut sides = first.sides;
    let mut reports = vec![first.report];
    if let Some(second) = found.into_iter().next() {
        // The second end is cut into the already changed brush.
        let geom = hp_geom::validate_solid(&sides).map_err(|e| e.to_string())?;
        let end = ext::beam_ends(&geom).into_iter().find(|e| e.side == second.end.side);
        if let Some(end) = end {
            match plan_one(state, objs, all, beam, &sides, &geom, end, opts) {
                Ok(f) => {
                    sides = f.sides;
                    reports.push(f.report);
                }
                Err(e) => log::debug!("extend to meet: the second end of solid {}: {e}", beam.id),
            }
        }
    }
    Ok((sides, reports))
}

#[allow(clippy::too_many_arguments)]
fn plan_one(
    state: &AppState,
    objs: &[ObjRef],
    all: &[u32],
    beam: &Beam,
    sides: &[Side],
    geom: &SolidGeom,
    end: BeamEnd,
    opts: &ExtendOptions,
) -> Result<Found, String> {
    let doc = state.doc.scene();
    // An end that is joined to another selected brush stays.
    let probe = end.center + end.axis * 0.25;
    let joined = all.iter().filter(|i| **i != beam.id).filter_map(|i| doc.solid(*i)).any(|n| {
        n.geom.valid
            && n.bounds.expand(0.5).contains_point(probe)
            && n.geom.faces.iter().all(|f| f.plane.distance(probe) < 0.05)
    });
    if joined {
        return Err("this end is joined to another selected brush".to_owned());
    }
    let way = Aabb::from_points(end.corners.iter().flat_map(|c| [*c, *c + end.axis * opts.max])).expand(1.0);
    let scene = contact_scene(
        state,
        objs,
        &ContactOptions { reach: 1.0, travel: 1.0, also: Some(way), mode: opts.mode, ..ContactOptions::default() },
    )
    .ok_or("it has no geometry")?;
    // A part of a door may meet another part that moves.
    let fixed = !doc.solid(beam.id).is_some_and(|n| match n.owner {
        hp_editor::Owner::Entity(e) => doc.entity(e).is_some_and(|x| moving(&x.entity.classname)),
        hp_editor::Owner::World => false,
    });
    let role = |r: &hp_shape::contact::Receiver| {
        if fixed && !opts.include_props && r.kind == ReceiverKind::Brush && moving(&r.label) {
            Prop::Skip
        } else if r.kind != ReceiverKind::Model || opts.include_props {
            Prop::Solid
        } else {
            prop_role(&r.label, r.bounds().size().max_element())
        }
    };
    let targets: Vec<Target> = scene
        .receivers()
        .iter()
        .filter(|r| r.bounds().intersects(&way) && role(r) != Prop::Through)
        .map(|r| Target { id: r.id, kind: r.kind, mesh: r.mesh(), bvh: r.bvh() })
        .collect();
    let holders: Vec<usize> = inside(&end, &targets);
    let mut back = 0.0;
    let used: Vec<Target> = if holders.is_empty() {
        targets
    } else {
        let name = holders.first().and_then(|i| scene.receivers().iter().find(|r| r.id == targets[*i].id));
        let name = name.map(|r| r.label.clone()).unwrap_or_default();
        if !opts.trim {
            return Err(format!("this end already goes into {name} (no gap)"));
        }
        back = (end.length - 1.0).max(0.0);
        holders.into_iter().map(|i| targets[i]).collect()
    };
    let patches = ext::first_layer(&end, ext::surface_ahead(&end, &used, back, opts.max));
    if patches.is_empty() {
        return Err(format!("no surface within {} units ahead of this end", opts.max));
    }
    let new = ext::plan_end(&end, &patches, opts.style).ok_or("no surface ahead of this end")?;
    if let Some(r) = patches
        .iter()
        .filter_map(|p| scene.receivers().iter().find(|r| r.id == p.id))
        .find(|r| role(r) == Prop::Skip)
    {
        return Err(format!("skipped: {} is ahead, and beams are not built against plants, small or loose props, or things that move", r.label));
    }
    if new.depth > ext::deepest_fit(&end) && opts.style == EndStyle::Match {
        return Err(format!(
            "the surface ahead is too uneven or runs along the beam: closing the gap would push the end {:.1} units in",
            new.depth
        ));
    }
    // The gap now: how far the surface ahead is from the end as it is.
    let height = |p: DVec3| (p - end.center).dot(end.normal) / end.axis.dot(end.normal);
    let gap_before = patches.iter().flat_map(|p| p.points.iter()).map(|p| height(*p)).fold(0.0, f64::max);
    let moved = (new.plane.dist - end.center.dot(new.plane.normal)) / end.axis.dot(new.plane.normal);
    if gap_before <= 0.001 && back == 0.0 {
        return Err("this end already meets the surface".to_owned());
    }
    let same_points = match (new.flat, new.id, new.kind) {
        (true, id, ReceiverKind::Brush) => {
            let owned = match id {
                ReceiverId::Solid(s) => vec![s],
                ReceiverId::Entity(e) => doc.entity_solid_ids(e),
            };
            owned.into_iter().filter_map(|s| doc.solid(s)).find_map(|n| {
                let s = n.solid.sides.get(new.face as usize)?;
                let p = hp_geom::Plane::from_side(s)?;
                p.flip().approx_eq(&new.plane, 1e-5, 0.02).then_some(s.plane)
            })
        }
        _ => None,
    };
    let plane = match same_points {
        // The numbers of the map, so both planes are one plane for the compiler too.
        Some([a, b, c]) => hp_geom::Plane::from_points(b, a, c)
            .filter(|p| p.normal.dot(end.axis) > 0.0)
            .or_else(|| hp_geom::Plane::from_points(a, b, c))
            .unwrap_or(new.plane),
        None => new.plane,
    };
    let made = ext::extended(sides, geom, &end, &plane, same_points).map_err(|e| e.message().to_owned())?;
    let shape = hp_geom::validate_solid(&made).map_err(|e| e.to_string())?;
    let name = scene.receivers().iter().find(|r| r.id == new.id).map(|r| r.label.clone()).unwrap_or_default();
    let report = EndReport {
        solid: beam.id,
        side: end.side,
        axis: end.axis,
        moved,
        gap_before,
        gap_after: new.gap,
        depth_after: new.depth,
        target: new.id,
        target_kind: new.kind,
        target_face: new.face,
        target_name: name,
        flat: new.flat,
        covered: new.covered,
        stretch_before: ext::texture_stretch(sides, geom),
        stretch: ext::texture_stretch(&made, &shape),
        outline: shape.face_for_side(end.side).map(|f| f.vertices.clone()).unwrap_or_default(),
    };
    Ok(Found { end, sides: made, report })
}

/// The targets the middle of the end is inside of.
fn inside(end: &BeamEnd, targets: &[Target]) -> Vec<usize> {
    let p = end.center - end.axis * 0.02;
    let mut out = Vec::new();
    for (i, t) in targets.iter().enumerate() {
        if !t.mesh.bounds().expand(0.01).contains_point(p) {
            continue;
        }
        let within = match t.kind {
            ReceiverKind::Brush => {
                t.mesh.normals.iter().enumerate().all(|(k, n)| (p - t.mesh.tri(k)[0]).dot(*n) < -1e-3)
            }
            // Behind the first face met on the way back out along the beam.
            _ => {
                let b = Aabb::from_points([p, p - end.axis * end.length]).expand(1e-3);
                let ray = hp_geom::Ray::new(p, -end.axis);
                let mut near: Option<(f64, f64)> = None;
                t.bvh.query(&b, |k| {
                    let [x, y, z] = t.mesh.tri(k as usize);
                    if let Some(s) = hp_geom::ray_triangle(&ray, x, y, z, false)
                        && s <= end.length
                        && near.is_none_or(|n| s < n.0)
                    {
                        near = Some((s, t.mesh.normals[k as usize].dot(-end.axis)));
                    }
                });
                near.is_some_and(|n| n.1 > 1e-3)
            }
        };
        if within {
            out.push(i);
        }
    }
    out
}

/// Measures an extended end as it is in the map now: the largest gap (+) left between it and
/// what it was made to meet, or else (-) how deep it goes in.
pub(crate) fn measured(state: &AppState, r: &EndReport) -> Option<f64> {
    let n = state.doc.scene().solid(r.solid)?;
    let end = ext::beam_ends(&n.geom).into_iter().find(|e| e.side == r.side)?;
    let refs = [ObjRef::Solid(r.solid)];
    let back = (r.depth_after + 2.0).min(end.length * 0.9);
    let opts = ContactOptions { reach: 16.0, travel: 0.0, ..ContactOptions::default() };
    let s = contact_scene(state, &refs, &opts)?;
    let targets: Vec<Target> = s
        .receivers()
        .iter()
        .filter(|x| x.id == r.target)
        .map(|x| Target { id: x.id, kind: x.kind, mesh: x.mesh(), bvh: x.bvh() })
        .collect();
    let met = ext::first_layer(&end, ext::surface_ahead(&end, &targets, back, 16.0));
    let height = |p: DVec3| (p - end.center).dot(end.normal) / end.axis.dot(end.normal);
    let (lo, hi) = met
        .iter()
        .flat_map(|p| p.points.iter())
        .map(|p| height(*p))
        .fold((f64::MAX, f64::MIN), |a, h| (a.0.min(h), a.1.max(h)));
    (lo <= hi).then_some(if hi > 1e-4 { hi } else { lo.min(0.0) })
}
