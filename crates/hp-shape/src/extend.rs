//! CSEET Precision Placement: extend (or trim) a brush so one end meets a surface with no
//! gap, without touching the planes or the texture of its long sides.

use glam::{DQuat, DVec3};
use hp_geom::{Aabb, Plane, SolidGeom};
use hp_vmf::Side;

use crate::contact::{Bvh, ReceiverId, ReceiverKind};
use crate::mesh::TriMesh;

/// Surfaces turned more than this from the end cannot be met by an angled cut.
const MIN_FACING: f64 = 0.17;
const SAME_PLANE: f64 = 0.02;

/// One end of a beam: a face whose neighbours all run the same way.
#[derive(Clone, Debug, PartialEq)]
pub struct BeamEnd {
    pub side: usize,
    /// Unit, out of the beam along its sides (not the face normal when the end is cut at an angle).
    pub axis: DVec3,
    pub normal: DVec3,
    /// Length of the beam along the axis, at the centre of the end.
    pub length: f64,
    pub corners: Vec<DVec3>,
    pub center: DVec3,
}

/// The ends of a brush, longest direction first. A box has six; a cone or a pyramid only
/// gives its faces whose edges run parallel.
pub fn beam_ends(geom: &SolidGeom) -> Vec<BeamEnd> {
    let edges = geom.edges();
    let near = |a: DVec3, b: DVec3| a.distance_squared(b) < 1e-3;
    let mut out: Vec<BeamEnd> = Vec::new();
    for f in &geom.faces {
        let on = |p: DVec3| f.vertices.iter().any(|v| near(*v, p));
        let mut dirs: Vec<(DVec3, f64)> = Vec::new();
        for [a, b] in &edges {
            let (tip, back) = match (on(*a), on(*b)) {
                (true, false) => (*a, *b),
                (false, true) => (*b, *a),
                _ => continue,
            };
            let d = tip - back;
            dirs.push((d.normalize_or_zero(), d.length()));
        }
        if dirs.len() < 3 {
            continue;
        }
        // The longest edge is the least disturbed by rounded corners.
        let axis = dirs.iter().max_by(|x, y| x.1.total_cmp(&y.1)).map_or(DVec3::ZERO, |x| x.0);
        if axis.dot(f.plane.normal) < 0.05 || dirs.iter().any(|(d, l)| (*d - axis).length() * l.min(64.0) > 0.25) {
            continue;
        }
        let length = dirs.iter().map(|d| d.1).sum::<f64>() / dirs.len() as f64;
        out.push(BeamEnd {
            side: f.side_index,
            axis,
            normal: f.plane.normal,
            length,
            corners: f.vertices.clone(),
            center: f.center(),
        });
    }
    out.sort_by(|a, b| b.length.total_cmp(&a.length));
    out
}

/// One mesh the beam may meet.
#[derive(Clone, Copy)]
pub struct Target<'a> {
    pub id: ReceiverId,
    pub kind: ReceiverKind,
    pub mesh: &'a TriMesh,
    pub bvh: &'a Bvh,
}

/// A piece of the surface ahead of the end, cut to the beam's outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    pub points: Vec<DVec3>,
    pub normal: DVec3,
    pub id: ReceiverId,
    pub kind: ReceiverKind,
    pub face: u32,
    /// Area seen along the beam.
    pub area: f64,
}

/// The surface straight ahead of the end, as the beam sees it: only what it would touch
/// first. `back` starts that far inside the beam (for ends that already stick into it).
pub fn surface_ahead(end: &BeamEnd, targets: &[Target], back: f64, max: f64) -> Vec<Patch> {
    let a = end.axis;
    let n = end.corners.len();
    // Side planes of the outline, looking out.
    let mut walls: Vec<Plane> = Vec::new();
    for i in 0..n {
        let (p, q) = (end.corners[i], end.corners[(i + 1) % n]);
        let Some(mut w) = Plane::from_normal_point((q - p).cross(a), p) else { continue };
        if w.distance(end.center) > 0.0 {
            w = w.flip();
        }
        walls.push(w);
    }
    let mut region = Aabb::from_points(end.corners.iter().flat_map(|c| [*c - a * back, *c + a * max]));
    region = region.expand(0.01);
    // Height along the axis above the end's own plane.
    let height = |p: DVec3| (p - end.center).dot(end.normal) / a.dot(end.normal);
    let mut found: Vec<(Patch, f64)> = Vec::new();
    for t in targets {
        t.bvh.query(&region, |i| {
            let normal = t.mesh.normals[i as usize];
            if normal.dot(a) > -1e-3 {
                return;
            }
            let mut poly = t.mesh.tri(i as usize).to_vec();
            for w in &walls {
                poly = hp_geom_clip(&poly, w);
                if poly.len() < 3 {
                    return;
                }
            }
            let area = hp_geom::polygon_area_vector(&poly).dot(a).abs();
            if area < 1e-6 {
                return;
            }
            let c = poly.iter().copied().sum::<DVec3>() / poly.len() as f64;
            let h = height(c);
            if h < -back - 1e-6 || h > max {
                return;
            }
            found.push((Patch { points: poly, normal, id: t.id, kind: t.kind, face: t.mesh.tags[i as usize], area }, h));
        });
    }
    // Keep what a ray from the beam meets first; pieces that are partly hidden are cut up, so
    // the part in sight still counts.
    let seen = |c: DVec3| {
        let h = height(c);
        let start = c - a * (h + back);
        let ray = hp_geom::Ray::new(start, a);
        let way = Aabb::from_points([start, c]).expand(1e-3);
        !targets.iter().any(|t| {
            let mut hidden = false;
            t.bvh.query(&way, |i| {
                if hidden || t.mesh.normals[i as usize].dot(a) > -1e-3 {
                    return;
                }
                let [x, y, z] = t.mesh.tri(i as usize);
                hidden = hp_geom::ray_triangle(&ray, x, y, z, false).is_some_and(|s| s >= 0.0 && s < h + back - 0.01);
            });
            hidden
        })
    };
    let mut out = Vec::new();
    for (p, _) in found {
        let mut work: Vec<([DVec3; 3], u32)> =
            (1..p.points.len() - 1).map(|k| ([p.points[0], p.points[k], p.points[k + 1]], 0)).collect();
        let whole = {
            let c = p.points.iter().copied().sum::<DVec3>() / p.points.len() as f64;
            seen(c) && p.points.iter().all(|q| seen(q.lerp(c, 0.02)))
        };
        if whole {
            out.push(p);
            continue;
        }
        while let Some((t, depth)) = work.pop() {
            let c = (t[0] + t[1] + t[2]) / 3.0;
            let area = (t[1] - t[0]).cross(t[2] - t[0]).dot(a).abs() * 0.5;
            if area < 1e-6 {
                continue;
            }
            let mids = [t[0].midpoint(t[1]), t[1].midpoint(t[2]), t[2].midpoint(t[0])];
            let n = [t[0], t[1], t[2], mids[0], mids[1], mids[2], c].iter().filter(|q| seen(q.lerp(c, 0.02))).count();
            if n == 0 {
                continue;
            }
            if n == 7 || depth >= 4 {
                out.push(Patch { points: t.to_vec(), area, ..p.clone() });
                continue;
            }
            for s in [[t[0], mids[0], mids[2]], [mids[0], t[1], mids[1]], [mids[2], mids[1], t[2]], mids] {
                work.push((s, depth + 1));
            }
        }
    }
    out
}

fn hp_geom_clip(poly: &[DVec3], w: &Plane) -> Vec<DVec3> {
    hp_geom::clip_polygon(poly, w, 1e-7).1
}

/// Only the surface the end meets first: where the way ahead has steps deeper than the beam is
/// thick (the edge of a platform with the ground far below), the parts behind the step are
/// left out, so the beam does not run through the platform to reach them.
pub fn first_layer(end: &BeamEnd, patches: Vec<Patch>) -> Vec<Patch> {
    let total: f64 = patches.iter().map(|p| p.area).sum();
    let height = |p: DVec3| (p - end.center).dot(end.normal) / end.axis.dot(end.normal);
    let mut order: Vec<(f64, f64, Patch)> = patches
        .into_iter()
        .map(|p| {
            let (lo, hi) = p.points.iter().map(|q| height(*q)).fold((f64::MAX, f64::MIN), |a, h| (a.0.min(h), a.1.max(h)));
            (lo, hi, p)
        })
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let thick = end
        .corners
        .iter()
        .map(|c| (*c - end.center).reject_from_normalized(end.axis).length())
        .fold(f64::MAX, f64::min);
    let step = thick.max(2.0);
    let mut layers: Vec<(f64, Vec<Patch>)> = Vec::new();
    let mut top = f64::NEG_INFINITY;
    for (lo, hi, p) in order {
        match layers.last_mut() {
            Some(l) if lo <= top + step => l.1.push(p),
            _ => layers.push((lo, vec![p])),
        }
        top = top.max(hi);
    }
    let share = |l: &[Patch]| l.iter().map(|p| p.area).sum::<f64>() / total.max(1e-9);
    let first = layers.iter().position(|l| share(&l.1) >= 0.25).unwrap_or(0);
    if layers.is_empty() { Vec::new() } else { layers.swap_remove(first).1 }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EndStyle {
    /// Cut the end to the angle of the surface.
    #[default]
    Match,
    /// Keep the angle of the end and push it in until no gap is left.
    Square,
}

/// Where the end goes.
#[derive(Clone, Debug, PartialEq)]
pub struct EndPlan {
    /// The new plane of the end, looking out of the beam.
    pub plane: Plane,
    /// The surface is one flat face and the end lies exactly on it.
    pub flat: bool,
    /// What the end meets (most of it).
    pub id: ReceiverId,
    pub kind: ReceiverKind,
    pub face: u32,
    /// Largest gap left between the end and the surface ahead of it.
    pub gap: f64,
    /// Deepest part of the end inside the surface.
    pub depth: f64,
    /// How much of the end has a surface ahead of it, 0 to 1.
    pub covered: f64,
}

/// Works out the new end from the surface ahead. An uneven surface (terrain, a model) is met
/// by the best fitting flat cut, pushed in just so far that no gap is left anywhere.
pub fn plan_end(end: &BeamEnd, patches: &[Patch], style: EndStyle) -> Option<EndPlan> {
    let total: f64 = patches.iter().map(|p| p.area).sum();
    if total <= 0.0 {
        return None;
    }
    // Area per flat face: normal, distance, area, first patch.
    let mut groups: Vec<(DVec3, f64, f64, usize)> = Vec::new();
    for (i, p) in patches.iter().enumerate() {
        let d = p.normal.dot(p.points[0]);
        match groups.iter_mut().find(|g| {
            g.0.dot(p.normal) > 1.0 - 1e-6 && p.points.iter().all(|q| (q.dot(g.0) - g.1).abs() < SAME_PLANE)
        }) {
            Some(g) => g.2 += p.area,
            None => groups.push((p.normal, d, p.area, i)),
        }
    }
    groups.sort_by(|x, y| y.2.total_cmp(&x.2));
    let outline = hp_geom::polygon_area_vector(&end.corners).dot(end.axis).abs().max(1e-9);
    let build = |plane: Plane, flat: bool, lead: usize| {
        // Along the axis: how far the surface is beyond the new end (+ gap, - depth).
        let (mut gap, mut depth) = (0.0f64, 0.0f64);
        for p in patches.iter().flat_map(|p| p.points.iter()) {
            let s = (p.dot(plane.normal) - plane.dist) / end.axis.dot(plane.normal);
            gap = gap.max(s);
            depth = depth.max(-s);
        }
        let p = &patches[lead];
        let covered = (total / outline).min(1.0);
        EndPlan { plane, flat, id: p.id, kind: p.kind, face: p.face, gap, depth, covered }
    };
    let pushed = |n: DVec3| {
        // Forward until the farthest point of the surface is reached.
        let far = patches.iter().flat_map(|p| p.points.iter()).map(|p| p.dot(n)).fold(f64::NEG_INFINITY, f64::max);
        Plane { normal: n, dist: far }
    };
    let lead = groups[0].3;
    if style == EndStyle::Square {
        return Some(build(pushed(end.normal), false, lead));
    }
    let mut options: Vec<EndPlan> = Vec::new();
    for g in groups.iter().take(4).filter(|g| -g.0.dot(end.axis) >= MIN_FACING) {
        options.push(build(Plane { normal: -g.0, dist: -g.1 }, true, g.3));
    }
    if let Some(n) = fit_normal(patches, end.axis).filter(|n| n.dot(end.axis) >= MIN_FACING) {
        options.push(build(pushed(n), false, lead));
    }
    options.push(build(pushed(end.normal), false, lead));
    // No gap first, then as little inside as possible; a flat face wins a tie.
    options.into_iter().min_by(|a, b| {
        let open = |p: &EndPlan| p.gap > 0.005;
        let cost = |p: &EndPlan| if open(p) { p.gap.max(p.depth) } else { p.depth } - if p.flat { 0.01 } else { 0.0 };
        open(a).cmp(&open(b)).then(cost(a).total_cmp(&cost(b)))
    })
}

/// How deep an end may go into an uneven surface before the way ahead is no surface to meet
/// at all (a wall that runs along the beam, a pile of things).
pub fn deepest_fit(end: &BeamEnd) -> f64 {
    let thick = end.corners.iter().map(|c| (*c - end.center).reject_from_normalized(end.axis).length());
    thick.fold(0.0, f64::max) * 2.0 + 2.0
}

/// Normal of the flat cut that follows the surface best, looking along `axis`.
fn fit_normal(patches: &[Patch], axis: DVec3) -> Option<DVec3> {
    let frame = crate::sweep::Frame::new(axis)?;
    let mut pts: Vec<(glam::DVec2, f64, f64)> = Vec::new();
    for p in patches {
        let w = p.area / p.points.len() as f64;
        pts.extend(p.points.iter().map(|q| (frame.p2(*q), frame.h(*q), w)));
    }
    let sum: f64 = pts.iter().map(|p| p.2).sum();
    let mid = pts.iter().map(|p| p.0 * p.2).sum::<glam::DVec2>() / sum;
    let mh = pts.iter().map(|p| p.1 * p.2).sum::<f64>() / sum;
    let (mut xx, mut xy, mut yy, mut xh, mut yh) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (q, h, w) in &pts {
        let (d, e) = (*q - mid, h - mh);
        xx += w * d.x * d.x;
        xy += w * d.x * d.y;
        yy += w * d.y * d.y;
        xh += w * d.x * e;
        yh += w * d.y * e;
    }
    let det = xx * yy - xy * xy;
    if det.abs() < 1e-9 * (xx + yy).powi(2).max(1e-12) {
        return None;
    }
    let (a, b) = ((xh * yy - yh * xy) / det, (yh * xx - xh * xy) / det);
    (frame.d - frame.e1 * a - frame.e2 * b).try_normalize()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtendIssue {
    Displacement,
    TooSteep,
    Invalid,
}

impl ExtendIssue {
    pub fn message(self) -> &'static str {
        match self {
            ExtendIssue::Displacement => "the end is a displacement",
            ExtendIssue::TooSteep => "the surface is so steep that the cut would reach the other end of the brush",
            ExtendIssue::Invalid => "the brush would not be a valid solid",
        }
    }
}

/// The brush with its end on `plane`. Every other side keeps its plane points and its
/// texture byte for byte; the texture of the end is turned with the end, so its scale stays.
/// `points`: plane points of the surface met (as in the VMF), reused so both planes are the
/// same numbers for the compiler.
pub fn extended(
    sides: &[Side],
    geom: &SolidGeom,
    end: &BeamEnd,
    plane: &Plane,
    points: Option<[DVec3; 3]>,
) -> Result<Vec<Side>, ExtendIssue> {
    if sides.iter().any(|s| s.disp.is_some()) {
        return Err(ExtendIssue::Displacement);
    }
    let hit = |p: DVec3| p + end.axis * ((plane.dist - p.dot(plane.normal)) / end.axis.dot(plane.normal));
    // The cut must stay clear of the other end.
    let reach = |p: DVec3| (hit(p) - p).dot(end.axis);
    let others: Vec<DVec3> =
        geom.vertices().filter(|v| !end.corners.iter().any(|c| c.distance_squared(*v) < 1e-3)).collect();
    if others.iter().any(|p| reach(*p) < 0.01) {
        return Err(ExtendIssue::TooSteep);
    }
    let center = hit(end.center);
    let mut out = sides.to_vec();
    let side = &mut out[end.side];
    let mut best = plane.to_points_at(center);
    if let Some([a, b, c]) = points {
        for q in [[a, b, c], [b, a, c]] {
            if Plane::from_points(q[0], q[1], q[2]).is_some_and(|p| p.approx_eq(plane, 1e-6, 1e-4)) {
                best = q;
            }
        }
    }
    side.plane = best;
    if end.normal.dot(plane.normal) < 1.0 - 1e-12 {
        let turn = DQuat::from_rotation_arc(end.normal, plane.normal);
        for ax in [&mut side.uaxis, &mut side.vaxis] {
            let scale = hp_geom::effective_scale(ax.scale);
            let at = end.center.dot(ax.axis) / scale + ax.shift;
            ax.axis = (turn * ax.axis).normalize_or(ax.axis);
            ax.shift = (at - center.dot(ax.axis) / scale).rem_euclid(4096.0);
        }
    }
    for s in &mut out {
        s.vertices_plus = None;
    }
    let made = hp_geom::validate_solid(&out).map_err(|_| ExtendIssue::Invalid)?;
    if (0..out.len()).any(|i| geom.face_for_side(i).is_some() && made.face_for_side(i).is_none()) {
        return Err(ExtendIssue::Invalid);
    }
    Ok(out)
}

/// Largest stretch of the texture on any face: 1 is none. The texture axes are compared with
/// what they measure on the face itself.
pub fn texture_stretch(sides: &[Side], geom: &SolidGeom) -> f64 {
    let mut worst = 1.0f64;
    for f in &geom.faces {
        let Some(s) = sides.get(f.side_index) else { continue };
        let q = hp_geom::axes_quality(s, f.plane.normal);
        worst = worst.max(if q > 1e-6 { 1.0 / q } else { f64::INFINITY });
    }
    worst
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contact::{ContactLevels, ContactScene, MovingShape, Piece, Receiver};
    use glam::DMat4;
    use std::sync::Arc;

    fn v(x: f64, y: f64, z: f64) -> DVec3 {
        DVec3::new(x, y, z)
    }

    fn sides_of(m: &TriMesh) -> Vec<Side> {
        let mut out: Vec<Side> = Vec::new();
        for (i, n) in m.normals.iter().enumerate() {
            let p = m.tri(i)[0];
            if out.iter().any(|s| Plane::from_side(s).is_some_and(|q| q.normal.dot(*n) > 0.9999)) {
                continue;
            }
            let plane = Plane::from_normal_point(*n, p).expect("plane");
            let mut s = Side { id: i as u32 + 1, plane: plane.to_points_at(p), ..Side::default() };
            hp_geom::reset_axes(&mut s, *n, hp_geom::TextureAlign::Face);
            out.push(s);
        }
        out
    }

    fn beam(turn: DQuat, at: DVec3) -> (Vec<Side>, SolidGeom) {
        let m = TriMesh::convex_box(v(-4.0, -4.0, -48.0), v(4.0, 4.0, 48.0), 0)
            .transformed(&DMat4::from_rotation_translation(turn, at));
        let s = sides_of(&m);
        let g = hp_geom::validate_solid(&s).expect("beam");
        (s, g)
    }

    fn mesh_of(g: &SolidGeom) -> TriMesh {
        let mut m = TriMesh::new();
        for f in &g.faces {
            m.add_polygon_facing(&f.vertices, f.plane.normal, f.side_index as u32);
        }
        m.closed = true;
        m
    }

    fn check_sides_kept(before: &[Side], after: &[Side], end: usize) {
        for (i, (a, b)) in before.iter().zip(after).enumerate() {
            if i != end {
                assert_eq!(a, b, "side {i} changed");
            }
        }
    }

    fn measure(g: &SolidGeom, target: &TriMesh, kind: ReceiverKind) -> f64 {
        let r = Receiver::new(ReceiverId::Solid(1), kind, String::new(), Piece::Mesh(Arc::new(target.clone())));
        let all = Aabb::new(DVec3::splat(-1e4), DVec3::splat(1e4));
        let s = ContactScene::new(MovingShape::from_mesh(mesh_of(g)), vec![r], all, 512.0, ContactLevels::default());
        s.probe(&DMat4::IDENTITY).nearest().expect("near").distance
    }

    #[test]
    fn a_box_has_its_long_ends_first() {
        let (_, g) = beam(DQuat::from_rotation_x(0.6), DVec3::ZERO);
        let e = beam_ends(&g);
        assert_eq!(e.len(), 6);
        let up = DQuat::from_rotation_x(0.6) * DVec3::Z;
        assert!(e[0].axis.dot(up).abs() > 1.0 - 1e-9 && e[1].axis.dot(up).abs() > 1.0 - 1e-9);
        assert!((e[0].length - 96.0).abs() < 1e-6);
    }

    #[test]
    fn turned_beams_meet_turned_slabs_exactly_and_keep_their_texture() {
        for (turn, slope) in [(0.0, 0.0), (0.0, 0.5), (0.4, 0.0), (0.7, -0.35), (1.1, 0.2)] {
            let q = DQuat::from_rotation_y(turn) * DQuat::from_rotation_z(turn * 0.7);
            let (sides, g) = beam(q, v(3.0, 5.0, 7.0));
            let up = q * DVec3::Z;
            let slab = TriMesh::convex_box(v(-400.0, -400.0, 0.0), v(400.0, 400.0, 16.0), 5).transformed(
                &DMat4::from_rotation_translation(q * DQuat::from_rotation_x(slope), v(3.0, 5.0, 7.0) + up * 120.0),
            );
            let bvh = Bvh::build(&slab);
            let t = Target { id: ReceiverId::Solid(1), kind: ReceiverKind::Brush, mesh: &slab, bvh: &bvh };
            let end = beam_ends(&g).into_iter().find(|e| e.axis.dot(up) > 0.99).expect("top end");
            let patches = surface_ahead(&end, &[t], 0.0, 512.0);
            let plan = plan_end(&end, &patches, EndStyle::Match).expect("plan");
            assert!(plan.flat && plan.gap < 1e-9 && plan.depth < 1e-9 && plan.covered > 0.999, "{plan:?}");
            let made = extended(&sides, &g, &end, &plan.plane, None).expect("extended");
            let geom = hp_geom::validate_solid(&made).expect("valid");
            check_sides_kept(&sides, &made, end.side);
            assert!(measure(&geom, &slab, ReceiverKind::Brush).abs() < 1e-3);
            assert!(texture_stretch(&made, &geom) < 1.0 + 1e-6);
            let scale = |s: &Side| (s.uaxis.scale, s.vaxis.scale, s.uaxis.axis.length());
            assert_eq!(scale(&sides[end.side]).0, scale(&made[end.side]).0);
        }
    }

    #[test]
    fn terrain_is_met_without_a_gap() {
        let mut hill = TriMesh::new();
        let f = |x: f64, y: f64| 90.0 + (x * 0.2).sin() * 2.0 + (y * 0.31).cos() * 1.5 + x * 0.3;
        for y in 0..=40 {
            for x in 0..=40 {
                let (px, py) = (f64::from(x) * 2.0 - 40.0, f64::from(y) * 2.0 - 40.0);
                hill.add_vertex(v(px, py, f(px, py)));
            }
        }
        for y in 0..40u32 {
            for x in 0..40u32 {
                let a = y * 41 + x;
                hill.add_tri_facing([a, a + 1, a + 42], DVec3::NEG_Z, 2);
                hill.add_tri_facing([a, a + 42, a + 41], DVec3::NEG_Z, 2);
            }
        }
        let bvh = Bvh::build(&hill);
        let t = Target { id: ReceiverId::Solid(1), kind: ReceiverKind::Displacement, mesh: &hill, bvh: &bvh };
        let (sides, g) = beam(DQuat::from_rotation_z(0.5), DVec3::ZERO);
        let end = beam_ends(&g).into_iter().find(|e| e.axis.z > 0.99).expect("top");
        let patches = surface_ahead(&end, &[t], 0.0, 512.0);
        let plan = plan_end(&end, &patches, EndStyle::Match).expect("plan");
        assert!(!plan.flat && plan.gap < 1e-9 && plan.depth > 0.1 && plan.depth < 3.0, "{plan:?}");
        let made = extended(&sides, &g, &end, &plan.plane, None).expect("extended");
        check_sides_kept(&sides, &made, end.side);
        let geom = hp_geom::validate_solid(&made).expect("valid");
        assert!(texture_stretch(&made, &geom) < 1.0 + 1e-6);
        let square = plan_end(&end, &patches, EndStyle::Square).expect("plan");
        assert!(square.gap < 1e-9 && square.depth > plan.depth && square.plane.normal.z > 0.999_999);
    }

    #[test]
    fn the_part_in_sight_behind_a_low_board_counts() {
        // A thin board covers the middle of one big face, whose centre is hidden by it.
        let (_, g) = beam(DQuat::IDENTITY, DVec3::ZERO);
        let board = TriMesh::convex_box(v(-99.0, -2.0, 60.0), v(99.0, 2.0, 60.9), 5);
        let slab = TriMesh::convex_box(v(-99.0, -99.0, 60.9), v(99.0, 99.0, 70.0), 6);
        let (a, b) = (Bvh::build(&board), Bvh::build(&slab));
        let t = |id, mesh, bvh| Target { id: ReceiverId::Solid(id), kind: ReceiverKind::Model, mesh, bvh };
        let end = beam_ends(&g).into_iter().find(|e| e.axis.z > 0.99).expect("top");
        let patches = first_layer(&end, surface_ahead(&end, &[t(1, &board, &a), t(2, &slab, &b)], 0.0, 512.0));
        let plan = plan_end(&end, &patches, EndStyle::Match).expect("plan");
        assert!(plan.gap < 1e-9 && (plan.depth - 0.9).abs() < 1e-6, "{plan:?}");
        assert!((plan.covered - 1.0).abs() < 0.05, "{plan:?}");
    }

    #[test]
    fn a_platform_edge_with_the_ground_far_below_stops_the_beam() {
        let (_, g) = beam(DQuat::IDENTITY, DVec3::ZERO);
        let near = TriMesh::convex_box(v(-99.0, -99.0, 60.0), v(1.0, 99.0, 64.0), 5);
        let far = TriMesh::convex_box(v(-99.0, -99.0, 300.0), v(99.0, 99.0, 310.0), 5);
        let (a, b) = (Bvh::build(&near), Bvh::build(&far));
        let t = |id, mesh, bvh| Target { id: ReceiverId::Solid(id), kind: ReceiverKind::Brush, mesh, bvh };
        let end = beam_ends(&g).into_iter().find(|e| e.axis.z > 0.99).expect("top");
        let patches = first_layer(&end, surface_ahead(&end, &[t(1, &near, &a), t(2, &far, &b)], 0.0, 512.0));
        let plan = plan_end(&end, &patches, EndStyle::Match).expect("plan");
        assert!(plan.flat && plan.id == ReceiverId::Solid(1), "{plan:?}");
        assert!((plan.covered - 0.625).abs() < 1e-6 && plan.gap < 1e-9 && plan.depth < 1e-9, "{plan:?}");
    }

    #[test]
    fn a_beam_that_sticks_in_is_trimmed_and_a_too_steep_cut_is_refused() {
        let (sides, g) = beam(DQuat::IDENTITY, DVec3::ZERO);
        let slab = TriMesh::convex_box(v(-99.0, -99.0, 40.0), v(99.0, 99.0, 56.0), 5);
        let bvh = Bvh::build(&slab);
        let t = Target { id: ReceiverId::Solid(1), kind: ReceiverKind::Brush, mesh: &slab, bvh: &bvh };
        let end = beam_ends(&g).into_iter().find(|e| e.axis.z > 0.99).expect("top");
        assert!(surface_ahead(&end, &[t], 0.0, 512.0).is_empty());
        let patches = surface_ahead(&end, &[t], 20.0, 512.0);
        let plan = plan_end(&end, &patches, EndStyle::Match).expect("plan");
        let made = extended(&sides, &g, &end, &plan.plane, None).expect("trimmed");
        let geom = hp_geom::validate_solid(&made).expect("valid");
        assert!((geom.aabb.max.z - 40.0).abs() < 1e-9);
        let steep = Plane::from_normal_point(v(-0.995, 0.0, 0.05).normalize(), v(4.0, 0.0, 48.0)).expect("plane");
        assert_eq!(extended(&sides, &g, &end, &steep, None), Err(ExtendIssue::TooSteep));
    }
}
