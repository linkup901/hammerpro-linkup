//! CSEET Precision Placement: the commands of the panel (Make Contact, Remove Intersection,
//! Align, Flush, Offset, Embed, Centre, Settle, Balance, Conform, Best seat, small steps),
//! shared by the menu, the panel and the MCP tools.

use glam::{DMat3, DMat4, DQuat, DVec3};
use hp_app::AppState;
use hp_editor::{FaceRef, ObjRef};
use hp_shape::contact::{
    ContactLevels, ContactScene, ContactStatus, Foot, MoveIssue, ReceiverId, ShapeMode, SupportPoint, tilt_degrees,
};

use super::place_contact::{ContactOptions, contact_scene};
use super::place_world as pw;
use super::tools_place as tp;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Command {
    MakeContact,
    RemoveIntersection,
    Align,
    /// Keep this gap.
    Offset(f64),
    /// Go this deep into the surface.
    Embed(f64),
    Centre,
    Settle,
    Balance,
    Conform,
    Seat,
    /// A small step (world space).
    Step(DVec3),
    /// A small step away from (+) or into (-) the nearest surface.
    StepOut(f64),
}

impl Command {
    /// The undo label.
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Command::MakeContact => "Make contact",
            Command::RemoveIntersection => "Remove intersection",
            Command::Align => "Align to surface",
            Command::Offset(_) => "Offset from surface",
            Command::Embed(_) => "Embed in surface",
            Command::Centre => "Centre on surface",
            Command::Settle => "Settle",
            Command::Balance => "Balance",
            Command::Conform => "Conform to ground",
            Command::Seat => "Best seat",
            Command::Step(_) | Command::StepOut(_) => "Precise step",
        }
    }

    /// Several selected objects are handled one after the other, lowest first.
    fn one_by_one(&self) -> bool {
        matches!(self, Command::Settle | Command::Balance | Command::Conform | Command::Seat)
    }

    /// The way the command goes when none is given.
    fn default_dir(&self) -> Option<DVec3> {
        self.one_by_one().then_some(DVec3::NEG_Z)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Options {
    /// Direction toward the surface; `None` = the nearest one (down for the ground commands).
    pub(crate) dir: Option<DVec3>,
    pub(crate) max: f64,
    pub(crate) max_tilt: f64,
    pub(crate) mode: ShapeMode,
    pub(crate) levels: ContactLevels,
    /// Overlaps with these objects are intended and stay.
    pub(crate) accepted: Vec<ReceiverId>,
    /// Handle the selection as one rigid object even for the ground commands.
    pub(crate) together: bool,
    /// Custom contact points, world space.
    pub(crate) points: Vec<DVec3>,
    /// Best seat may move the object this far sideways to a place where its whole base stands.
    pub(crate) slide: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            dir: None,
            max: 1024.0,
            max_tilt: 45.0,
            mode: ShapeMode::Auto,
            levels: ContactLevels::default(),
            accepted: Vec::new(),
            together: false,
            points: Vec::new(),
            slide: 0.0,
        }
    }
}

/// One measured contact in words.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Measure {
    pub(crate) id: ReceiverId,
    pub(crate) name: String,
    pub(crate) face: u32,
    pub(crate) distance: f64,
    pub(crate) status: ContactStatus,
    pub(crate) normal: DVec3,
    pub(crate) on_receiver: DVec3,
    pub(crate) contained: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct UnitReport {
    pub(crate) refs: Vec<ObjRef>,
    pub(crate) name: String,
    pub(crate) before: Vec<Measure>,
    /// Measured on the map after the change, not on what the command meant to do.
    pub(crate) after: Vec<Measure>,
    pub(crate) moved: DVec3,
    pub(crate) tilt: f64,
    pub(crate) supports: Vec<SupportPoint>,
    /// What carries it afterwards (ground commands).
    pub(crate) rest: Option<RestReport>,
    /// The pose Best seat chose.
    pub(crate) pose: Option<&'static str>,
    /// The collision model goes into something the visible mesh does not.
    pub(crate) collision: Vec<Measure>,
    pub(crate) stayed: Option<String>,
}

/// What an object stands on after a ground command.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RestReport {
    pub(crate) on: Vec<String>,
    pub(crate) area: f64,
    pub(crate) stable: bool,
    pub(crate) whole_base: bool,
    pub(crate) feet_carried: usize,
    pub(crate) feet: usize,
    /// How far to move it so its whole base stands, when it does not.
    pub(crate) better_spot: Option<DVec3>,
}

/// How far beside an object a place for its whole base is looked for.
const SPOT_REACH: f64 = 16.0;
/// Best seat does not drop things farther than this unless a distance is asked for.
pub(crate) const SEAT_DROP: f64 = 48.0;

impl UnitReport {
    pub(crate) fn changed(&self) -> bool {
        self.stayed.is_none()
    }
}

pub(crate) fn measures(s: &ContactScene, m: &DMat4) -> Vec<Measure> {
    s.probe(m)
        .contacts
        .iter()
        .map(|c| Measure {
            id: c.id,
            name: s.receiver(c.receiver).map(|r| r.label.clone()).unwrap_or_default(),
            face: c.face,
            distance: c.distance,
            status: s.levels().status(c.distance),
            normal: c.normal,
            on_receiver: c.on_receiver,
            contained: c.contained,
        })
        .collect()
}

fn scene_options(o: &Options, dir: Option<DVec3>, bounds: hp_geom::Aabb) -> ContactOptions {
    let also = dir.map(|d| {
        let ahead = hp_geom::Aabb::new(bounds.min + d * o.max, bounds.max + d * o.max);
        bounds.union(&ahead).expand(8.0)
    });
    ContactOptions {
        reach: 64.0,
        travel: 64.0,
        also,
        mode: o.mode,
        points: o.points.clone(),
        levels: o.levels,
    }
}

pub(crate) fn scene_for(state: &AppState, refs: &[ObjRef], o: &Options, dir: Option<DVec3>) -> Option<ContactScene> {
    let hint = refs
        .iter()
        .filter_map(|r| pw::obj_for(state, *r, false))
        .fold(hp_geom::Aabb::EMPTY, |b, x| b.union(&x.hint));
    contact_scene(state, refs, &scene_options(o, dir, hint))
}

/// The directions of the object that may lie on a surface, its forward direction and the
/// point it turns about.
pub(crate) fn own_axes(state: &AppState, refs: &[ObjRef], s: &ContactScene) -> (Vec<DVec3>, DVec3, DVec3) {
    let c = s.moving().bounds().center();
    let first = refs.first().and_then(|r| pw::obj_for(state, *r, false));
    if let Some(o) = &first
        && !o.models.is_empty()
    {
        let r = o.rotation();
        let a = [r.x_axis, r.y_axis, r.z_axis];
        return (a.iter().flat_map(|x| [*x, -*x]).collect(), r.x_axis, c);
    }
    let mut sides: Vec<DVec3> = Vec::new();
    for n in s.moving().mesh().normals.iter() {
        if !sides.iter().any(|k| k.dot(*n) > 0.9999) {
            sides.push(*n);
        }
        if sides.len() >= 64 {
            break;
        }
    }
    (sides, DVec3::X, c)
}

pub(crate) fn feet_for(state: &AppState, refs: &[ObjRef], s: &ContactScene, down: DVec3, o: &Options) -> Vec<Foot> {
    if !o.points.is_empty() {
        return o.points.iter().map(|p| Foot::point(*p)).collect();
    }
    let (sides, forward, _) = own_axes(state, refs, s);
    let d = down.normalize_or(DVec3::NEG_Z);
    // Of a leaning object, the side it stands on: its feet stay its feet.
    let own = sides.into_iter().max_by(|a, b| a.dot(d).total_cmp(&b.dot(d))).filter(|a| a.dot(d) > 0.7);
    s.feet(own.unwrap_or(d), forward)
}

fn solve(
    state: &AppState,
    refs: &[ObjRef],
    s: &ContactScene,
    cmd: Command,
    o: &Options,
) -> Result<(DMat4, Option<&'static str>), String> {
    let i = DMat4::IDENTITY;
    let dir = o.dir;
    let down = dir.or(cmd.default_dir()).unwrap_or(DVec3::NEG_Z);
    let feet = || feet_for(state, refs, s, down, o);
    let e = |m: MoveIssue| m.message().to_owned();
    let m = match cmd {
        Command::MakeContact => s.make_contact(&i, dir, o.max),
        Command::RemoveIntersection => s.remove_intersection(&i, &o.accepted),
        Command::Align => {
            let (sides, _, pivot) = own_axes(state, refs, s);
            s.align_to_surface(&i, &sides, pivot, dir, o.max)
        }
        Command::Offset(d) => s.set_distance(&i, dir, d.max(0.0), o.max),
        Command::Embed(d) => s.set_distance(&i, dir, -d.max(0.0), o.max),
        Command::Settle => s.settle(&i, down, o.max),
        Command::Balance => s.balance(&i, &feet(), down, o.max, o.max_tilt),
        Command::Conform => s.conform(&i, &feet(), down, o.max),
        Command::Seat => {
            if dir.is_none()
                && let Some(why) = hangs_on_wall(s, o.max)
            {
                return Err(why);
            }
            let feet = feet();
            let (mut m, mut how) = s.best_seat(&i, &feet, down, o.max, o.max_tilt).map_err(e)?;
            if o.slide > 0.0
                && !s.rest(&m, &feet, down).whole_base
                && let Some(spot) = s.flat_spot(&m, &feet, down, o.slide)
            {
                (m, how) = (spot, "slide");
            }
            return Ok((m, Some(how)));
        }
        Command::Step(d) => Ok(DMat4::from_translation(d)),
        Command::StepOut(d) => match s.probe(&i).nearest() {
            Some(c) => Ok(DMat4::from_translation(c.normal * d)),
            None => Err(MoveIssue::NoSurface),
        },
        Command::Centre => {
            let hit = match dir {
                Some(d) => s.cast(&i, d, o.max).map(|h| (h.receiver, h.face, h.normal)),
                None => s.probe(&i).nearest().map(|c| (c.receiver, c.face, c.normal)),
            };
            let (r, face, normal) = hit.ok_or_else(|| e(MoveIssue::NoSurface))?;
            let r = s.receiver(r).ok_or("no surface")?;
            // The whole flat face the object is on, or the whole model side.
            let mut lo = hp_geom::Aabb::EMPTY;
            let mesh = r.mesh();
            for k in 0..mesh.tris.len() {
                if mesh.tags[k] == face && mesh.normals[k].dot(normal) > 0.9 {
                    for p in mesh.tri(k) {
                        lo.extend(p);
                    }
                }
            }
            let centre = if lo.is_empty() { mesh.bounds().center() } else { flat_centre(mesh, face, normal) };
            Ok(s.centre_on(&i, centre, normal))
        }
    };
    m.map(|m| (m, None)).map_err(e)
}

/// Why Best seat must not drop this object: it hangs on a wall, or nothing is near below it.
pub(super) fn hangs_on_wall(s: &ContactScene, max: f64) -> Option<String> {
    let i = DMat4::IDENTITY;
    let below = s.cast(&i, DVec3::NEG_Z, max.max(SEAT_DROP)).map(|h| h.t);
    let size = s.moving().bounds().size();
    // A table close below it: it only stands near a wall.
    if below.is_some_and(|t| t <= (size.z * 0.25).max(4.0)) || s.probe(&i).contacts.iter().any(|c| c.distance < 0.0 && c.normal.z > 0.5) {
        return None;
    }
    let wall = s.probe(&i).contacts.into_iter().find(|c| {
        let big = s.receiver(c.receiver).is_some_and(|r| {
            r.kind != hp_shape::contact::ReceiverKind::Model || r.bounds().size().max_element() > size.max_element() * 2.0
        });
        big && c.distance.abs() <= 1.5 && c.normal.z.abs() < 0.3
    });
    let far = below.map_or("nothing is below it".to_owned(), |t| format!("the surface below is {t:.1} units down"));
    if let Some(w) = wall {
        let name = s.receiver(w.receiver).map(|r| r.label.clone()).unwrap_or_default();
        return Some(format!("it hangs on a wall ({name}); {far}. Use Place against wall (Alt+L) for it"));
    }
    if below.is_none_or(|t| t > max) {
        return Some(format!(
            "{far}: too far for Best seat. If it belongs on a wall use Place against wall (Alt+L); to drop it use Settle"
        ));
    }
    None
}

fn flat_centre(mesh: &hp_shape::TriMesh, face: u32, normal: DVec3) -> DVec3 {
    let (mut sum, mut area) = (DVec3::ZERO, 0.0);
    for k in 0..mesh.tris.len() {
        if mesh.tags[k] == face && mesh.normals[k].dot(normal) > 0.9 {
            let [a, b, c] = mesh.tri(k);
            let w = (b - a).cross(c - a).length();
            sum += (a + b + c) / 3.0 * w;
            area += w;
        }
    }
    if area > 0.0 { sum / area } else { mesh.bounds().center() }
}

/// Runs a command on objects in one undo step. With `dry` the map is left as it was.
pub(crate) fn run(
    state: &mut AppState,
    refs: &[ObjRef],
    cmd: Command,
    o: &Options,
    label: &str,
    dry: bool,
) -> Result<Vec<UnitReport>, String> {
    run_with(state, refs, cmd, o, label, dry, |_, _| {})
}

/// The lines of the objects where the command would put them, and what it would do.
pub(crate) fn preview(
    state: &mut AppState,
    refs: &[ObjRef],
    cmd: Command,
    o: &Options,
    lines: impl Fn(&AppState, &[ObjRef], &mut Vec<[DVec3; 2]>),
) -> Result<(Vec<[DVec3; 2]>, Vec<UnitReport>), String> {
    let mut out = Vec::new();
    let r = run_with(state, refs, cmd, o, "Preview", true, |s, r| lines(s, r, &mut out))?;
    Ok((out, r))
}

/// `seen` looks at the map while the command is in effect.
fn run_with(
    state: &mut AppState,
    refs: &[ObjRef],
    cmd: Command,
    o: &Options,
    label: &str,
    dry: bool,
    mut seen: impl FnMut(&AppState, &[ObjRef]),
) -> Result<Vec<UnitReport>, String> {
    if super::tools::busy(state) {
        return Err("another edit is in progress".to_owned());
    }
    let units: Vec<(Vec<ObjRef>, String, f64)> = if cmd.one_by_one() && !o.together {
        let mut u: Vec<_> = tp::units_from(state, Vec::new(), refs.to_vec(), false, true)
            .into_iter()
            .map(|u| (u.refs, super::place_scan::label(&u.obj), u.obj.hint.min.z))
            .collect();
        // What stands lowest first, so stacked things follow what carries them.
        u.sort_by(|a, b| a.2.total_cmp(&b.2));
        u
    } else {
        let name = match refs {
            [one] => pw::obj_for(state, *one, false).map(|x| super::place_scan::label(&x)).unwrap_or_default(),
            _ => format!("{} objects", refs.len()),
        };
        vec![(refs.to_vec(), name, 0.0)]
    };
    if units.is_empty() || refs.is_empty() {
        return Err("select an object first".to_owned());
    }
    if units.len() > 512 {
        return Err("at most 512 objects at once".to_owned());
    }
    let mut out = Vec::new();
    // Nested into the step of a review proposal when one is being staged.
    let nested = state.doc.in_transaction();
    if !nested || dry {
        state.doc.begin(label.to_owned());
    }
    let mut failed = None;
    for (refs, name, _) in units {
        match one(state, &refs, cmd, o) {
            Ok(mut r) => {
                r.name = name;
                out.push(r);
            }
            Err(e) => {
                failed = Some(e);
                break;
            }
        }
    }
    seen(state, refs);
    let changed = out.iter().any(UnitReport::changed);
    if failed.is_some() || dry || !changed {
        if !nested {
            state.doc.cancel();
        }
    } else if !nested {
        state.doc.commit();
    }
    match failed {
        Some(e) => Err(e),
        None => Ok(out),
    }
}

fn one(state: &mut AppState, refs: &[ObjRef], cmd: Command, o: &Options) -> Result<UnitReport, String> {
    // Best seat looks near; an explicit distance under the default is respected as it is.
    let near = Options { max: o.max.min(SEAT_DROP), ..o.clone() };
    let o = if cmd == Command::Seat && o.dir.is_none() { &near } else { o };
    // The points of this object where it is now (objects are handled one after the other).
    let mine = Options { points: super::place_contact::custom_points(state, refs), ..o.clone() };
    let o = if o.mode == ShapeMode::CustomPoints { &mine } else { o };
    let dir = o.dir.or(cmd.default_dir());
    let s = scene_for(state, refs, o, dir).ok_or("the object has no geometry")?;
    let i = DMat4::IDENTITY;
    let mut r = UnitReport { refs: refs.to_vec(), before: measures(&s, &i), ..UnitReport::default() };
    let (m, pose) = match solve(state, refs, &s, cmd, o) {
        Ok(x) => x,
        Err(e) => {
            r.stayed = Some(e);
            return Ok(r);
        }
    };
    r.pose = pose;
    let c = s.moving().bounds().center();
    r.moved = m.transform_point3(c) - c;
    r.tilt = tilt_degrees(&i, &m);
    let turned = !DMat3::from_mat4(m).abs_diff_eq(DMat3::IDENTITY, 1e-12);
    if r.moved.length() < 1e-5 && !turned {
        r.stayed = Some(MoveIssue::AlreadyTouching.message().to_owned());
        return Ok(r);
    }
    tp::apply_moves(&mut state.doc, &vec![(refs.to_vec(), m)]).map_err(|e| e.to_string())?;
    finish(state, refs, cmd, o, &m, &mut r);
    Ok(r)
}

/// Measures the objects where they are in the map now.
fn finish(state: &AppState, refs: &[ObjRef], cmd: Command, o: &Options, m: &DMat4, r: &mut UnitReport) {
    let mut now = o.clone();
    now.points = o.points.iter().map(|p| m.transform_point3(*p)).collect();
    if let Some(s) = scene_for(state, refs, &now, None) {
        let i = DMat4::IDENTITY;
        r.after = measures(&s, &i);
        if cmd.one_by_one() {
            let down = o.dir.unwrap_or(DVec3::NEG_Z);
            let feet = feet_for(state, refs, &s, down, &now);
            r.supports = s.supports(&i, &feet, down, 64.0);
            let rest = s.rest(&i, &feet, down);
            let spot = if rest.whole_base { None } else { s.flat_spot(&i, &feet, down, SPOT_REACH) };
            r.rest = Some(RestReport {
                on: rest.on.iter().filter_map(|k| s.receiver(*k)).map(|x| x.label.clone()).collect(),
                area: rest.area,
                stable: rest.stable,
                whole_base: rest.whole_base,
                feet_carried: rest.feet_carried,
                feet: rest.feet,
                better_spot: spot.map(|m| m.w_axis.truncate()),
            });
        }
    }
    if o.mode == ShapeMode::Auto || o.mode == ShapeMode::RenderMesh {
        r.collision = collision_overlaps(state, refs, &now, &r.after);
    }
}

/// Overlaps of the collision model that the visible mesh does not have (spec section 10).
pub(crate) fn collision_overlaps(state: &AppState, refs: &[ObjRef], o: &Options, seen: &[Measure]) -> Vec<Measure> {
    let model = refs.iter().any(|r| pw::obj_for(state, *r, false).is_some_and(|x| !x.models.is_empty()));
    if !model {
        return Vec::new();
    }
    let c = Options { mode: ShapeMode::Collision, points: Vec::new(), ..o.clone() };
    let Some(s) = scene_for(state, refs, &c, None) else { return Vec::new() };
    measures(&s, &DMat4::IDENTITY)
        .into_iter()
        .filter(|m| m.distance < -0.25)
        .filter(|m| !seen.iter().any(|x| x.id == m.id && x.distance < -o.levels.tolerance))
        .collect()
}

/// Makes the plane of `face` one with the plane of `onto` by moving the object of `face` (its
/// whole entity or group, or the given objects). `rotate`: turn it first when the faces are not parallel.
pub(crate) fn flush(
    state: &mut AppState,
    face: FaceRef,
    onto: FaceRef,
    refs: Option<Vec<ObjRef>>,
    rotate: bool,
    gap: f64,
    label: &str,
    dry: bool,
) -> Result<(DVec3, f64), String> {
    if super::tools::busy(state) {
        return Err("another edit is in progress".to_owned());
    }
    let read = |f: FaceRef| {
        let n = state.doc.scene().solid(f.solid)?;
        let g = n.geom.face_for_side(f.side)?;
        Some((g.plane, g.center(), n.owner))
    };
    let (a, ca, owner) = read(face).ok_or("the first face does not exist")?;
    let (b, _, other) = read(onto).ok_or("the second face does not exist")?;
    let refs = refs.unwrap_or_else(|| {
        vec![match owner {
            hp_editor::Owner::Entity(e) => ObjRef::Entity(e),
            hp_editor::Owner::World => ObjRef::Solid(face.solid),
        }]
    });
    let moving = state.doc.scene().expand_solids(&refs);
    if moving.contains(&onto.solid) || (owner == other && owner != hp_editor::Owner::World) {
        return Err("both faces belong to the same object".to_owned());
    }
    // Side by side (both look the same way) or face to face, whichever is closer.
    let want = if a.normal.dot(b.normal) >= 0.0 { b.normal } else { -b.normal };
    let angle = a.normal.dot(want).clamp(-1.0, 1.0).acos().to_degrees();
    let mut m = DMat4::IDENTITY;
    // Brushes off the grid are stored with rounded points: a hair of a degree is parallel, and
    // what is left of it is in the answer.
    let parallel = angle <= if rotate { 1e-4 } else { 0.1 };
    if !parallel {
        if !rotate {
            return Err(format!("the faces are not parallel ({angle:.3} degrees apart); allow turning the object"));
        }
        m = hp_shape::contact::turn_about(ca, DQuat::from_rotation_arc(a.normal, want));
    }
    let d = b.normal * (b.dist - ca.dot(b.normal) + gap);
    m = DMat4::from_translation(d) * m;
    if d.length() < 1e-9 && parallel {
        return Err("the faces are already flush".to_owned());
    }
    let moves = vec![(refs, m)];
    state.doc.begin(label.to_owned());
    let done = tp::apply_moves(&mut state.doc, &moves).map_err(|e| e.to_string());
    // The rest after the change, measured on the map.
    let left = state
        .doc
        .scene()
        .solid(face.solid)
        .and_then(|n| n.geom.face_for_side(face.side))
        .map(|g| g.vertices.iter().map(|v| (v.dot(b.normal) - b.dist - gap).abs()).fold(0.0, f64::max))
        .unwrap_or(f64::NAN);
    if dry || done.is_err() {
        state.doc.cancel();
    } else {
        state.doc.commit();
    }
    done.map(|()| (d, left))
}
