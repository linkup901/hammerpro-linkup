//! CSEET: Hammer UV face operations, ported from the generic parts of the Map Audit Tool's "Hammer UV"
//! (`model_hammer_uv`): there, each model triangle became a brush face whose `uaxis`/`vaxis` were solved
//! from three points and their texture coordinates, and edited alignments were read back with a check that
//! faces sharing a vertex agree on its coordinate. Here the same maths works on brush faces:
//!
//! - [`fit_axes`]: the texture axes that put three points of a face at three given texel coordinates
//!   (shift, scale, rotation and skew in one step), [`Document::fit_face_texture`] applies it;
//! - [`wrap_axes`]: the axes that continue a face's texture across a shared edge onto a neighbour (the
//!   neighbour's texture is the first one folded about the edge), [`Document::continue_texture`] applies it;
//! - [`Document::fix_texture_seams`]: the fix of the `texture_seam` check: every group of side-by-side faces
//!   with the same material continues the texture of its largest face, so shared vertices get one coordinate.

use std::collections::{HashMap, HashSet, VecDeque};

use glam::{DQuat, DVec3};
use hp_vmf::{Side, TexAxis};

use crate::selection::FaceRef;
use crate::{Document, EditError, EditResult, Id};

/// Undo label of [`Document::fit_face_texture`].
pub const FIT_TEXTURE_LABEL: &str = "Fit texture";
/// Undo label of [`Document::continue_texture`] and [`Document::fix_texture_seams`].
pub const CONTINUE_TEXTURE_LABEL: &str = "Continue texture";

/// Texture coordinate (texels) of `p` along one axis, as the compiler computes it.
pub fn texel(p: DVec3, a: &TexAxis) -> f64 {
    let n = a.axis.try_normalize().unwrap_or(DVec3::X);
    if a.scale.abs() < 1e-12 { 0.0 } else { p.dot(n) / a.scale + a.shift }
}

/// The axes that map the three points `p` to the texel coordinates `t` (u, v), or `None` when the triangle
/// is too thin or the coordinates collapse. Port of the Map Audit Tool `axes()`: the solved projection vector
/// g (texel = g . p + offset) becomes a unit axis, a scale of 1/|g| and a shift.
pub fn fit_axes(p: [DVec3; 3], t: [[f64; 2]; 3]) -> Option<(TexAxis, TexAxis)> {
    let e = p[1] - p[0];
    let f = p[2] - p[0];
    let (ee, ff, ef) = (e.dot(e), f.dot(f), e.dot(f));
    let det = ee * ff - ef * ef;
    if !det.is_finite() || det <= 1e-14 * (ee * ff).max(1.0) {
        return None;
    }
    let mut out = [TexAxis::default(); 2];
    for (k, slot) in out.iter_mut().enumerate() {
        let du = t[1][k] - t[0][k];
        let dv = t[2][k] - t[0][k];
        let g = ((du * ff - dv * ef) * e + (dv * ee - du * ef) * f) / det;
        let len = g.length();
        if !len.is_finite() || len < 1e-9 {
            return None;
        }
        let offset = t[0][k] - g.dot(p[0]);
        *slot = TexAxis { axis: g / len, scale: 1.0 / len, shift: offset };
    }
    // The two axes must not be parallel (that would collapse the texture to a line).
    if out[0].axis.cross(out[1].axis).length() < 1e-6 {
        return None;
    }
    Some((out[0], out[1]))
}

/// Axes that continue `from`'s texture onto a face with normal `to_normal` that shares the edge through
/// `edge_point`: the axes are turned about the edge by the angle between the faces, and the shift is moved
/// so the edge keeps its texel coordinates. Coplanar faces get the same mapping.
pub fn wrap_axes(from: &Side, from_normal: DVec3, to_normal: DVec3, edge_point: DVec3) -> (TexAxis, TexAxis) {
    let (a, b) = (from_normal.normalize_or_zero(), to_normal.normalize_or_zero());
    let q = if a.dot(b) > 1.0 - 1e-9 || a.dot(b) < -1.0 + 1e-9 { DQuat::IDENTITY } else { DQuat::from_rotation_arc(a, b) };
    let turn = |ax: &TexAxis| {
        let axis = q * ax.axis;
        let mut out = TexAxis { axis, ..*ax };
        out.shift = texel(edge_point, ax) - (texel(edge_point, &out) - ax.shift);
        out
    };
    (turn(&from.uaxis), turn(&from.vaxis))
}

fn same_point(a: DVec3, b: DVec3) -> bool {
    a.distance_squared(b) < 1e-4
}

/// The first edge (two points) the polygons share, if any.
fn shared_edge(a: &[DVec3], b: &[DVec3]) -> Option<(DVec3, DVec3)> {
    let shared: Vec<DVec3> = a.iter().copied().filter(|p| b.iter().any(|q| same_point(*p, *q))).collect();
    (shared.len() >= 2).then(|| (shared[0], shared[1]))
}

fn poly_area(v: &[DVec3]) -> f64 {
    let mut s = DVec3::ZERO;
    for i in 1..v.len().saturating_sub(1) {
        s += (v[i] - v[0]).cross(v[i + 1] - v[0]);
    }
    s.length() * 0.5
}

impl Document {
    fn face_poly(&self, f: FaceRef) -> Option<(Vec<DVec3>, DVec3)> {
        let n = self.scene.solids.get(&f.solid)?;
        let g = n.geom.face_for_side(f.side)?;
        Some((g.vertices.clone(), g.plane.normal))
    }

    /// Sets the texture of `face` so the three points `points` (on the face's plane) get the texel coordinates
    /// `texels`. One undo step. Fails when the triangle is degenerate.
    pub fn fit_face_texture(&mut self, face: FaceRef, points: [DVec3; 3], texels: [[f64; 2]; 3]) -> EditResult<()> {
        let (u, v) = fit_axes(points, texels)
            .ok_or_else(|| EditError::Invalid("the three points are too close to a line to fit a texture".into()))?;
        let n = self.scene.solids.get(&face.solid).ok_or(EditError::Nothing("no such solid"))?;
        let mut s = n.solid.clone();
        let side = s.sides.get_mut(face.side).ok_or(EditError::Nothing("no such face"))?;
        side.uaxis = u;
        side.vaxis = v;
        side.rotation = 0.0;
        self.tx(FIT_TEXTURE_LABEL, |doc| {
            doc.update_solids(vec![(face.solid, s)]);
            Ok(())
        })
    }

    /// Continues the texture of `from` onto each face of `to` that shares an edge with it (or lies on the
    /// same plane), as [`wrap_axes`]. One undo step. Returns the faces changed.
    pub fn continue_texture(&mut self, from: FaceRef, to: &[FaceRef]) -> EditResult<usize> {
        let (src_poly, src_n) = self.face_poly(from).ok_or(EditError::Nothing("the source face has no polygon"))?;
        let src = self
            .scene
            .solids
            .get(&from.solid)
            .and_then(|n| n.solid.sides.get(from.side))
            .cloned()
            .ok_or(EditError::Nothing("no such face"))?;
        let mut changes: Vec<(FaceRef, TexAxis, TexAxis)> = Vec::new();
        for f in to {
            if *f == from {
                continue;
            }
            let Some((poly, n)) = self.face_poly(*f) else { continue };
            let point = match shared_edge(&src_poly, &poly) {
                Some((a, _)) => a,
                None if n.dot(src_n) > 1.0 - 1e-6 && (n.dot(poly[0]) - src_n.dot(src_poly[0])).abs() < 1e-3 => src_poly[0],
                None => continue,
            };
            let (u, v) = wrap_axes(&src, src_n, n, point);
            changes.push((*f, u, v));
        }
        self.apply_axes(changes, src.rotation)
    }

    fn apply_axes(&mut self, changes: Vec<(FaceRef, TexAxis, TexAxis)>, rotation: f64) -> EditResult<usize> {
        let mut by_solid: HashMap<Id, hp_vmf::Solid> = HashMap::new();
        let mut count = 0;
        for (f, u, v) in changes {
            let Some(n) = self.scene.solids.get(&f.solid) else { continue };
            let s = by_solid.entry(f.solid).or_insert_with(|| n.solid.clone());
            if let Some(side) = s.sides.get_mut(f.side)
                && (side.uaxis != u || side.vaxis != v)
            {
                side.uaxis = u;
                side.vaxis = v;
                side.rotation = rotation;
                count += 1;
            }
        }
        if count == 0 {
            return Ok(0);
        }
        self.tx(CONTINUE_TEXTURE_LABEL, |doc| {
            doc.update_solids(by_solid.into_iter().collect());
            Ok(count)
        })
    }

    /// Fix of `texture_seam`: the faces are grouped by material and shared edges; each group continues the
    /// texture of its largest face, face after face from it. One undo step. Returns the faces changed.
    pub fn fix_texture_seams(&mut self, faces: &[FaceRef]) -> EditResult<usize> {
        struct F {
            r: FaceRef,
            poly: Vec<DVec3>,
            normal: DVec3,
            material: String,
            area: f64,
        }
        let mut list: Vec<F> = Vec::new();
        let mut seen: HashSet<FaceRef> = HashSet::new();
        for f in faces {
            if !seen.insert(*f) {
                continue;
            }
            let Some(n) = self.scene.solids.get(&f.solid) else { continue };
            let Some(side) = n.solid.sides.get(f.side) else { continue };
            let Some((poly, normal)) = self.face_poly(*f) else { continue };
            let area = poly_area(&poly);
            list.push(F { r: *f, poly, normal, material: side.material.to_ascii_lowercase(), area });
        }
        let mut done = vec![false; list.len()];
        // Current axes of each face as the propagation sets them.
        let mut axes: HashMap<FaceRef, Side> = HashMap::new();
        for f in &list {
            if let Some(s) = self.scene.solids.get(&f.r.solid).and_then(|n| n.solid.sides.get(f.r.side)) {
                axes.insert(f.r, s.clone());
            }
        }
        let mut changes: Vec<(FaceRef, TexAxis, TexAxis, f64)> = Vec::new();
        loop {
            let Some(start) = (0..list.len())
                .filter(|&i| !done[i])
                .max_by(|&a, &b| list[a].area.total_cmp(&list[b].area).then(b.cmp(&a)))
            else {
                break;
            };
            done[start] = true;
            let mut queue = VecDeque::from([start]);
            while let Some(i) = queue.pop_front() {
                for j in 0..list.len() {
                    if done[j] || list[j].material != list[i].material {
                        continue;
                    }
                    let Some((a, _)) = shared_edge(&list[i].poly, &list[j].poly) else { continue };
                    let Some(src) = axes.get(&list[i].r).cloned() else { continue };
                    let (u, v) = wrap_axes(&src, list[i].normal, list[j].normal, a);
                    if let Some(s) = axes.get_mut(&list[j].r) {
                        s.uaxis = u;
                        s.vaxis = v;
                        s.rotation = src.rotation;
                    }
                    changes.push((list[j].r, u, v, src.rotation));
                    done[j] = true;
                    queue.push_back(j);
                }
            }
        }
        let mut by_solid: HashMap<Id, hp_vmf::Solid> = HashMap::new();
        let mut count = 0;
        for (f, u, v, rot) in changes {
            let Some(n) = self.scene.solids.get(&f.solid) else { continue };
            let s = by_solid.entry(f.solid).or_insert_with(|| n.solid.clone());
            if let Some(side) = s.sides.get_mut(f.side)
                && (side.uaxis != u || side.vaxis != v)
            {
                side.uaxis = u;
                side.vaxis = v;
                side.rotation = rot;
                count += 1;
            }
        }
        if count == 0 {
            return Ok(0);
        }
        self.tx(CONTINUE_TEXTURE_LABEL, |doc| {
            doc.update_solids(by_solid.into_iter().collect());
            Ok(count)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Owner;
    use crate::tests::{box_sides, check_undo_redo};

    fn tex(p: DVec3, s: &Side) -> [f64; 2] {
        [texel(p, &s.uaxis), texel(p, &s.vaxis)]
    }

    #[test]
    fn fit_reproduces_the_coordinates() {
        let p = [DVec3::new(0.0, 0.0, 0.0), DVec3::new(64.0, 0.0, 0.0), DVec3::new(0.0, 64.0, 0.0)];
        let t = [[10.0, 20.0], [138.0, 20.0], [10.0, -44.0]];
        let (u, v) = fit_axes(p, t).expect("fit");
        for (pi, ti) in p.iter().zip(t) {
            assert!((texel(*pi, &u) - ti[0]).abs() < 1e-9);
            assert!((texel(*pi, &v) - ti[1]).abs() < 1e-9);
        }
        assert!((u.scale - 0.5).abs() < 1e-9 && (v.scale - 1.0).abs() < 1e-9);
        assert!(fit_axes([DVec3::ZERO, DVec3::X, DVec3::X * 2.0], t).is_none(), "collinear");
        assert!(fit_axes(p, [[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]]).is_none(), "collapsed texture");
    }

    #[test]
    fn wrap_continues_across_a_corner() {
        let make = || {
            let mut doc = Document::new_empty();
            let id = doc.create_solid(box_sides(DVec3::ZERO, DVec3::splat(64.0), "BRICK/A"), Owner::World).expect("s");
            (doc, id)
        };
        let (doc, id) = make();
        let n = &doc.scene.solids[&id];
        // Top face (+Z) and the +X face share the edge x=64, z=64.
        let find = |want: DVec3| {
            (0..n.solid.sides.len())
                .find(|&i| n.geom.face_for_side(i).is_some_and(|g| g.plane.normal.dot(want) > 0.99))
                .expect("face")
        };
        let (top, side) = (FaceRef::new(id, find(DVec3::Z)), FaceRef::new(id, find(DVec3::X)));
        let (mut doc2, _) = make();
        check_undo_redo(&mut doc2, |d| assert_eq!(d.continue_texture(top, &[side]).expect("wrap"), 1));
        let s = &doc2.scene.solids[&id].solid;
        let edge = [DVec3::new(64.0, 0.0, 64.0), DVec3::new(64.0, 64.0, 64.0)];
        for p in edge {
            let (a, b) = (tex(p, &s.sides[top.side]), tex(p, &s.sides[side.side]));
            assert!((a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6, "{a:?} {b:?}");
        }
        // Moving down the side face moves away from the edge at the same texel rate as across the top.
        let down = tex(DVec3::new(64.0, 0.0, 0.0), &s.sides[side.side]);
        let back = tex(DVec3::new(0.0, 0.0, 64.0), &s.sides[top.side]);
        let at = tex(edge[0], &s.sides[top.side]);
        let d1 = ((down[0] - at[0]).powi(2) + (down[1] - at[1]).powi(2)).sqrt();
        let d2 = ((back[0] - at[0]).powi(2) + (back[1] - at[1]).powi(2)).sqrt();
        assert!((d1 - d2).abs() < 1e-6);
        let (mut doc3, _) = make();
        check_undo_redo(&mut doc3, |d| {
            d.fit_face_texture(
                top,
                [DVec3::new(0.0, 0.0, 64.0), DVec3::new(64.0, 0.0, 64.0), DVec3::new(0.0, 64.0, 64.0)],
                [[0.0, 0.0], [256.0, 0.0], [0.0, 256.0]],
            )
            .expect("fit")
        });
    }

    #[test]
    fn seams_are_fixed() {
        let mut doc = Document::new_empty();
        doc.create_solid(box_sides(DVec3::ZERO, DVec3::splat(64.0), "CONCRETE/A"), Owner::World).expect("a");
        let mut b = box_sides(DVec3::new(64.0, 0.0, 0.0), DVec3::new(128.0, 64.0, 64.0), "CONCRETE/A");
        for s in &mut b {
            s.uaxis.shift += 7.0;
            s.vaxis.scale = 0.5;
        }
        doc.create_solid(b, Owner::World).expect("b");
        let probs = doc.check_problems(None);
        let seam = probs.iter().find(|p| p.code == "texture_seam").expect("seam").clone();
        assert!(seam.fixable && seam.manual_fix_only());
        check_undo_redo(&mut doc, |d| assert!(d.fix_problem(&seam).expect("fix")));
        assert!(!doc.check_problems(None).iter().any(|p| p.code == "texture_seam"));
    }
}
