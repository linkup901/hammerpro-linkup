use glam::DVec3;
use hp_geom::{Aabb, Primitive, PrimitiveParams};

use crate::scene::Owner;
use crate::selection::{FaceRef, ObjRef, SelectOp};
use crate::{Document, EditError, EditResult, Id};

pub const DEFAULT_TRIM_WIDTH: f64 = 8.0;
pub const DEFAULT_TRIM_THICKNESS: f64 = 2.0;
pub const MAX_TRIM_BOARDS: usize = 2048;
const WALL_MAX_Z: f64 = 0.7;
const KEY_STEP: f64 = 0.5;

#[derive(Clone, Debug, PartialEq)]
pub struct TrimOptions {
    pub width: f64,
    pub thickness: f64,
    pub vertical: bool,
    pub top: bool,
    pub bottom: bool,
}

impl Default for TrimOptions {
    fn default() -> Self {
        Self { width: DEFAULT_TRIM_WIDTH, thickness: DEFAULT_TRIM_THICKNESS, vertical: true, top: false, bottom: false }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrimFace {
    pub points: Vec<DVec3>,
    pub normal: DVec3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EdgeKind {
    Vertical,
    Top,
    Bottom,
    Other,
}

fn kind_of(a: DVec3, b: DVec3, center: DVec3) -> EdgeKind {
    let Some(dir) = (b - a).try_normalize() else { return EdgeKind::Other };
    if dir.z.abs() > 0.95 {
        return EdgeKind::Vertical;
    }
    if dir.z.abs() > 0.2 {
        return EdgeKind::Other;
    }
    if (a.z + b.z) * 0.5 >= center.z { EdgeKind::Top } else { EdgeKind::Bottom }
}

fn wanted(kind: EdgeKind, o: &TrimOptions) -> bool {
    match kind {
        EdgeKind::Vertical => o.vertical,
        EdgeKind::Top => o.top,
        EdgeKind::Bottom => o.bottom,
        EdgeKind::Other => false,
    }
}

fn key(a: DVec3, b: DVec3) -> [i64; 6] {
    let q =
        |p: DVec3| [(p.x / KEY_STEP).round() as i64, (p.y / KEY_STEP).round() as i64, (p.z / KEY_STEP).round() as i64];
    let (qa, qb) = (q(a), q(b));
    let (lo, hi) = if qa <= qb { (qa, qb) } else { (qb, qa) };
    [lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]]
}

fn prism(a: DVec3, b: DVec3, across: [DVec3; 3]) -> [DVec3; 8] {
    let [p, q, r] = across;
    [a, b, b + p, a + p, a + q, b + q, b + r, a + r]
}

fn center(points: &[DVec3]) -> DVec3 {
    points.iter().fold(DVec3::ZERO, |s, p| s + *p) / points.len().max(1) as f64
}

pub fn trim_boards(faces: &[TrimFace], o: &TrimOptions) -> Vec<[DVec3; 8]> {
    trim_boards_with(faces, o, None)
}

/// `buried`: whole-brush mode. Edges whose board would sit against a face hidden inside another solid (the probe
/// point just in front of the face near the edge is inside a world solid) get no board and no corner post, and
/// an edge shared by two coplanar selected faces (a wall that continues flat across two brushes) gets nothing.
/// Corner posts are made once per edge line.
pub fn trim_boards_with(
    faces: &[TrimFace],
    o: &TrimOptions,
    buried: Option<&dyn Fn(usize, DVec3) -> bool>,
) -> Vec<[DVec3; 8]> {
    if !(o.width.is_finite() && o.width > 0.0 && o.thickness.is_finite() && o.thickness > 0.0) {
        return Vec::new();
    }
    let walls: Vec<(&TrimFace, DVec3)> = faces
        .iter()
        .filter(|f| f.points.len() >= 3 && f.normal.is_finite() && f.normal.z.abs() < WALL_MAX_Z)
        .map(|f| (f, center(&f.points)))
        .collect();
    let mut seen: Vec<([i64; 6], usize, DVec3, DVec3)> = Vec::new();
    let mut posts: Vec<[i64; 6]> = Vec::new();
    let mut edges: Vec<([i64; 6], usize, DVec3)> = Vec::new();
    if buried.is_some() {
        for (fi, (face, _)) in walls.iter().enumerate() {
            let n = face.normal.normalize();
            let count = face.points.len();
            for i in 0..count {
                edges.push((key(face.points[i], face.points[(i + 1) % count]), fi, n));
            }
        }
    }
    let mut out = Vec::new();
    for (fi, (face, c)) in walls.iter().enumerate() {
        let n = face.normal.normalize();
        let pts = &face.points;
        let count = pts.len();
        // Whole brushes: on a face narrower than two boards (the end of a wall) the two vertical boards share it.
        let width = match (buried, n.cross(DVec3::Z).try_normalize()) {
            (Some(_), Some(h)) => {
                let (lo, hi) = pts.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.dot(h)), hi.max(p.dot(h))));
                o.width.min((hi - lo) * 0.5)
            }
            _ => o.width,
        };
        for i in 0..count {
            let (a, b) = (pts[i], pts[(i + 1) % count]);
            let kind = kind_of(a, b, *c);
            if !wanted(kind, o) {
                continue;
            }
            let Some(dir) = (b - a).try_normalize() else { continue };
            let mut w = n.cross(dir);
            if (*c - a).dot(w) < 0.0 {
                w = -w;
            }
            let mut start = 0.0;
            let k = key(a, b);
            if let Some(test) = buried {
                let mid = (a + b) * 0.5;
                if test(fi, mid + w * 0.5 + n * 0.25) {
                    continue;
                }
                if edges.iter().any(|e| e.0 == k && e.1 != fi && e.2.dot(n) > 0.99) {
                    continue;
                }
            }
            let mid = (a + b) * 0.5;
            let partner = match buried {
                // Face selections: the first face met on this edge line, as before.
                None => seen.iter().find(|s| s.0 == k && s.1 != fi).copied(),
                // Whole brushes: up to four faces can share a line (brushes touching along an edge). Pair with an
                // inside corner (both faces in front of each other) first, else an outside corner whose post is
                // not inside a solid; faces that only meet across a solid are not a corner.
                Some(test) => {
                    let pairs = seen.iter().filter(|s| s.0 == k && s.1 != fi && s.2.dot(n) < 0.99);
                    let pairs: Vec<_> = pairs
                        .filter(|s| {
                            let (s1, s2) = ((s.3 - mid).dot(n), (*c - mid).dot(s.2));
                            (s1 > 1e-3 && s2 > 1e-3) || (s1 < -1e-3 && s2 < -1e-3)
                        })
                        .copied()
                        .collect();
                    pairs.iter().find(|s| (s.3 - mid).dot(n) > 1e-3).copied().or_else(|| {
                        pairs.iter().find(|s| !test(usize::MAX, mid + (n + s.2) * (o.thickness * 0.5))).copied()
                    })
                }
            };
            if let Some((_, other, on, oc)) = partner {
                let side = (oc - mid).dot(n);
                if side < -1e-3 && on.dot(n) < 0.99 {
                    let _ = other;
                    if !posts.contains(&k) {
                        posts.push(k);
                        out.push(prism(a, b, [n * o.thickness, on * o.thickness, (n + on) * o.thickness]));
                    }
                } else if side > 1e-3 {
                    start = o.thickness;
                }
            }
            seen.push((k, fi, n, *c));
            let (mut a2, mut b2) = (a, b);
            let len = (b - a).length();
            // Whole brushes: where the end of a top or bottom edge runs into another solid, the board starts where
            // the face comes out of it, one board thickness further (room for the board of the wall it meets).
            let (mut cut_a, mut cut_b) = (false, false);
            if let (Some(test), EdgeKind::Top | EdgeKind::Bottom) = (buried, kind) {
                let hidden = |s: f64| test(fi, a + dir * s + w * 0.5 + n * 0.25);
                let visible_from = |from_a: bool| -> Option<f64> {
                    let at = |s: f64| if from_a { s } else { len - s };
                    if !hidden(at(0.25)) {
                        return Some(0.0);
                    }
                    let mut s = 0.25;
                    while s < len && hidden(at(s)) {
                        s += 1.0;
                    }
                    if s >= len {
                        return None;
                    }
                    let (mut lo, mut hi) = ((s - 1.0).max(0.0), s);
                    for _ in 0..24 {
                        let m = (lo + hi) * 0.5;
                        if hidden(at(m)) { lo = m } else { hi = m }
                    }
                    Some(hi)
                };
                let (Some(sa), Some(sb)) = (visible_from(true), visible_from(false)) else { continue };
                if sa > 0.0 {
                    a2 = a + dir * (sa + o.thickness);
                    cut_a = true;
                }
                if sb > 0.0 {
                    b2 = b - dir * (sb + o.thickness);
                    cut_b = true;
                }
                if (b2 - a2).dot(dir) <= 0.05 {
                    continue;
                }
            }
            if matches!(kind, EdgeKind::Top | EdgeKind::Bottom) && o.vertical {
                let prev = (pts[(i + count - 1) % count], a);
                let next = (b, pts[(i + 2) % count]);
                if !cut_a && kind_of(prev.0, prev.1, *c) == EdgeKind::Vertical {
                    a2 += dir * width;
                }
                if !cut_b && kind_of(next.0, next.1, *c) == EdgeKind::Vertical {
                    b2 -= dir * width;
                }
                if (b2 - a2).dot(dir) <= 0.05 {
                    continue;
                }
            }
            let far = width.max(start + 0.5);
            let base = [a2 + w * start, b2 + w * start, b2 + w * far, a2 + w * far];
            let t = n * o.thickness;
            out.push([base[0], base[1], base[2], base[3], base[0] + t, base[1] + t, base[2] + t, base[3] + t]);
            if out.len() >= MAX_TRIM_BOARDS {
                return out;
            }
        }
    }
    out
}

impl Document {
    pub fn trim_faces(&self, faces: &[FaceRef]) -> Vec<FaceRef> {
        if !faces.is_empty() {
            return faces.to_vec();
        }
        let mut out = Vec::new();
        for id in self.selected_solid_ids() {
            let Some(node) = self.scene.solids.get(&id) else { continue };
            for f in &node.geom.faces {
                let Some(side) = node.solid.sides.get(f.side_index) else { continue };
                let tool = side.material.trim().get(..6).is_some_and(|p| p.eq_ignore_ascii_case("tools/"));
                if !tool && f.normal().z.abs() < WALL_MAX_Z {
                    out.push(FaceRef::new(id, f.side_index));
                }
            }
        }
        out
    }

    /// Trims for the given faces, or for the wall faces of the selected solids when `faces` is empty
    /// (whole-brush mode, see [`Document::trim_plan_ext`]).
    pub fn trim_plan(&self, faces: &[FaceRef], o: &TrimOptions) -> Vec<[DVec3; 8]> {
        self.trim_plan_ext(faces, o, faces.is_empty())
    }

    /// `whole`: the faces are every wall face of whole brushes, so faces hidden against another world solid
    /// (touching brushes) get no boards and coplanar seams get no boards or posts. Face selections (`whole`
    /// false) are trimmed exactly as picked.
    pub fn trim_plan_ext(&self, faces: &[FaceRef], o: &TrimOptions, whole: bool) -> Vec<[DVec3; 8]> {
        let refs = self.trim_faces(faces);
        let mut owners = Vec::new();
        let list: Vec<TrimFace> = refs
            .iter()
            .filter_map(|f| {
                let node = self.scene.solids.get(&f.solid)?;
                let face = node.geom.face_for_side(f.side)?;
                let n = face.plane.normal;
                if face.vertices.len() >= 3 && n.is_finite() && n.z.abs() < WALL_MAX_Z {
                    owners.push(f.solid);
                }
                Some(TrimFace { points: face.vertices.clone(), normal: n })
            })
            .collect();
        if !whole {
            return trim_boards(&list, o);
        }
        // Whole brushes: a wall face lying inside a coplanar, same-facing face of another world solid (the end
        // of a wall that overlaps the next one) is not a wall of its own.
        let mut kept = Vec::with_capacity(list.len());
        let mut kept_owners = Vec::with_capacity(list.len());
        let mut wall = 0;
        for f in list {
            let is_wall = f.points.len() >= 3 && f.normal.is_finite() && f.normal.z.abs() < WALL_MAX_Z;
            if !is_wall {
                kept.push(f);
                continue;
            }
            let own = owners.get(wall).copied();
            wall += 1;
            if !self.face_covered(&f, own) {
                kept.push(f);
                kept_owners.extend(own);
            }
        }
        let (list, owners) = (kept, kept_owners);
        let inside = |wall: usize, p: DVec3| -> bool {
            let own = owners.get(wall).copied();
            let probe = Aabb::new(p, p).expand(1.0);
            self.solids_in_box(&probe).into_iter().any(|id| {
                if Some(id) == own {
                    return false;
                }
                let Some(node) = self.scene.solids.get(&id) else { return false };
                node.owner == Owner::World
                    && !node.geom.faces.is_empty()
                    && node.geom.faces.iter().all(|f| f.plane.distance(p) < -0.01)
            })
        };
        trim_boards_with(&list, o, Some(&inside))
    }

    /// True when every corner of `face` lies on a coplanar, same-facing face of another world solid.
    fn face_covered(&self, face: &TrimFace, own: Option<Id>) -> bool {
        let n = face.normal.normalize();
        let d = n.dot(face.points[0]);
        let bounds = Aabb::from_points(face.points.iter().copied()).expand(1.0);
        self.solids_in_box(&bounds).into_iter().any(|id| {
            if Some(id) == own {
                return false;
            }
            let Some(node) = self.scene.solids.get(&id) else { return false };
            if node.owner != Owner::World {
                return false;
            }
            node.geom.faces.iter().any(|g| {
                let m = g.plane.normal;
                if g.vertices.len() < 3 || m.dot(n) < 0.999 || (m.dot(g.vertices[0]) - d).abs() > 0.05 {
                    return false;
                }
                face.points.iter().all(|p| {
                    let count = g.vertices.len();
                    (0..count).all(|i| {
                        let (a, b) = (g.vertices[i], g.vertices[(i + 1) % count]);
                        (b - a).cross(*p - a).dot(m) >= -0.05
                    }) || (0..count).all(|i| {
                        let (a, b) = (g.vertices[i], g.vertices[(i + 1) % count]);
                        (b - a).cross(*p - a).dot(m) <= 0.05
                    })
                })
            })
        })
    }

    pub fn add_trims(&mut self, faces: &[FaceRef], o: &TrimOptions, material: &str) -> EditResult<Vec<Id>> {
        self.add_trims_ext(faces, o, material, faces.is_empty())
    }

    pub fn add_trims_ext(
        &mut self,
        faces: &[FaceRef],
        o: &TrimOptions,
        material: &str,
        whole: bool,
    ) -> EditResult<Vec<Id>> {
        let boards = self.trim_plan_ext(faces, o, whole);
        if boards.is_empty() {
            return Err(EditError::Nothing("no wall edge to trim"));
        }
        self.tx("Add trims", |doc| {
            let mut ids = Vec::with_capacity(boards.len());
            for points in &boards {
                let bounds = Aabb::from_points(points.iter().copied());
                if bounds.size().min_element() < 0.05 {
                    continue;
                }
                let params = PrimitiveParams {
                    kind: Primitive::Block,
                    bounds,
                    material: material.to_owned(),
                    ..PrimitiveParams::default()
                };
                let made = doc.create_primitive(&params, Owner::World)?;
                let id = *made.first().ok_or(EditError::Nothing("no solid created"))?;
                doc.set_solid_vertices(id, points)?;
                ids.push(id);
            }
            let objs: Vec<ObjRef> = ids.iter().map(|id| ObjRef::Solid(*id)).collect();
            if objs.len() > 1 {
                doc.group(&objs)?;
            }
            doc.select(&objs, SelectOp::Replace);
            Ok(ids)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(x0: f64, x1: f64, y: f64, normal: DVec3) -> TrimFace {
        TrimFace {
            points: vec![
                DVec3::new(x0, y, 0.0),
                DVec3::new(x1, y, 0.0),
                DVec3::new(x1, y, 128.0),
                DVec3::new(x0, y, 128.0),
            ],
            normal,
        }
    }

    fn side(x: f64, y0: f64, y1: f64, normal: DVec3) -> TrimFace {
        TrimFace {
            points: vec![
                DVec3::new(x, y0, 0.0),
                DVec3::new(x, y1, 0.0),
                DVec3::new(x, y1, 128.0),
                DVec3::new(x, y0, 128.0),
            ],
            normal,
        }
    }

    fn bounds(b: &[DVec3; 8]) -> Aabb {
        Aabb::from_points(b.iter().copied())
    }

    #[test]
    fn an_outside_corner_gets_two_boards_and_a_corner_post() {
        let front = wall(0.0, 256.0, 0.0, DVec3::NEG_Y);
        let right = side(256.0, 0.0, 256.0, DVec3::X);
        let o = TrimOptions::default();
        let boards = trim_boards(&[front, right], &o);
        assert_eq!(boards.len(), 5, "two ends per wall, one shared corner post");
        let post = boards.iter().map(bounds).find(|b| b.min.x >= 255.9 && b.max.y <= 0.1).expect("corner post");
        assert!(
            (post.size().x - 2.0).abs() < 1e-9
                && (post.size().y - 2.0).abs() < 1e-9
                && (post.size().z - 128.0).abs() < 1e-9
        );
        let corner_front = boards
            .iter()
            .map(bounds)
            .find(|b| b.max.x >= 255.9 && b.min.x >= 247.9 && b.max.y <= 0.1)
            .expect("front board");
        assert_eq!((corner_front.size().x, corner_front.size().y), (8.0, 2.0), "8 wide on the wall, 2 thick outward");
        assert!(corner_front.max.y <= 0.0 + 1e-9, "the board sits on the outside of the wall");
    }

    #[test]
    fn an_inside_corner_does_not_overlap() {
        let back = wall(0.0, 256.0, 256.0, DVec3::NEG_Y);
        let left = side(0.0, 0.0, 256.0, DVec3::X);
        let boards = trim_boards(&[back, left], &TrimOptions::default());
        let at_corner: Vec<Aabb> = boards.iter().map(bounds).filter(|b| b.min.x < 16.0 && b.max.y > 240.0).collect();
        assert_eq!(at_corner.len(), 2);
        let (a, b) = (at_corner[0], at_corner[1]);
        let overlap = a.min.x < b.max.x - 1e-6
            && b.min.x < a.max.x - 1e-6
            && a.min.y < b.max.y - 1e-6
            && b.min.y < a.max.y - 1e-6;
        assert!(!overlap, "{a:?} {b:?}");
    }

    #[test]
    fn top_and_bottom_boards_stop_at_the_corner_boards() {
        let front = wall(0.0, 256.0, 0.0, DVec3::NEG_Y);
        let o = TrimOptions { top: true, bottom: true, ..TrimOptions::default() };
        let boards = trim_boards(std::slice::from_ref(&front), &o);
        assert_eq!(boards.len(), 4);
        let top = boards.iter().map(bounds).find(|b| b.max.z >= 127.9 && b.min.z >= 119.9).expect("top");
        assert_eq!((top.min.x, top.max.x), (8.0, 248.0));
        let floor =
            TrimFace { points: front.points.iter().map(|p| DVec3::new(p.x, p.z, 0.0)).collect(), normal: DVec3::Z };
        assert!(trim_boards(&[floor], &o).is_empty(), "floors and roofs are not walls");
        assert!(trim_boards(&[front], &TrimOptions { width: 0.0, ..o }).is_empty());
    }
}
