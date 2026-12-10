//! CSEET: automatic nodraw by visibility, in three strengths.
//!
//! - **Safe**: Hammer Pro's own "Nodraw on hidden faces" (faces entirely covered by other brushes).
//! - **Smart**: also faces no player eye can see. Eyes stand on every walkable surface (crouch, stand and
//!   jump heights), rays go from points spread over each face to every eye, and anything close to a place
//!   the player can stand is never touched.
//! - **Aggressive**: the same with fewer eyes, fewer face samples and a smaller safety margin: more faces,
//!   more risk. Every face changed should be re-checked after later edits (see the `nodraw_sliver` check).
//!
//! Generic: no game or map specific rule; eyes come from the map's own floors, player starts and cameras.

use glam::DVec3;
use rayon::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NodrawMode {
    #[default]
    Safe,
    Smart,
    Aggressive,
}

impl NodrawMode {
    pub fn id(self) -> &'static str {
        match self {
            NodrawMode::Safe => "safe",
            NodrawMode::Smart => "smart",
            NodrawMode::Aggressive => "aggressive",
        }
    }

    pub fn params(self) -> Option<VisParams> {
        match self {
            NodrawMode::Safe => None,
            NodrawMode::Smart => Some(VisParams {
                floor_step: 48.0,
                eye_heights: &[28.0, 64.0, 100.0, 140.0],
                margin: 256.0,
                face_samples: 4,
            }),
            NodrawMode::Aggressive => Some(VisParams {
                floor_step: 96.0,
                eye_heights: &[36.0, 72.0, 110.0],
                margin: 200.0,
                face_samples: 2,
            }),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct VisParams {
    /// Spacing of the eye points on walkable surfaces.
    pub floor_step: f64,
    /// Eye heights above the floor (crouch, stand, jump...).
    pub eye_heights: &'static [f64],
    /// A face this close to any eye is always kept.
    pub margin: f64,
    /// Samples per face side (n x n grid, plus the centre).
    pub face_samples: usize,
}

/// A convex solid that blocks sight: its planes (`n·x <= d` inside) and bounds.
#[derive(Clone, Debug)]
pub struct Blocker {
    pub planes: Vec<(DVec3, f64)>,
    pub min: DVec3,
    pub max: DVec3,
}

/// A face that may become nodraw.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub owner: usize,
    pub side: usize,
    pub normal: DVec3,
    pub poly: Vec<DVec3>,
}

pub fn inside(b: &Blocker, p: DVec3, eps: f64) -> bool {
    b.planes.iter().all(|(n, d)| n.dot(p) - d < -eps)
}

/// Does the open segment a..b pass through the inside of the blocker?
pub fn segment_hits(b: &Blocker, a: DVec3, e: DVec3) -> bool {
    let lo = a.min(e);
    let hi = a.max(e);
    if b.min.x > hi.x || b.max.x < lo.x || b.min.y > hi.y || b.max.y < lo.y || b.min.z > hi.z || b.max.z < lo.z {
        return false;
    }
    let dir = e - a;
    let (mut t0, mut t1): (f64, f64) = (1e-4, 1.0 - 1e-4);
    for (n, d) in &b.planes {
        let denom = n.dot(dir);
        let dist = d - n.dot(a);
        if denom.abs() < 1e-12 {
            if dist < 0.01 {
                return false;
            }
            continue;
        }
        let t = dist / denom;
        if denom < 0.0 {
            t0 = t0.max(t);
        } else {
            t1 = t1.min(t);
        }
        if t0 >= t1 {
            return false;
        }
    }
    t1 - t0 > 1e-6
}

/// Uniform grid over the blockers so a ray only tests the ones near it.
pub struct BlockerGrid<'a> {
    blockers: &'a [Blocker],
    origin: DVec3,
    cell: f64,
    dims: [usize; 3],
    cells: Vec<Vec<u32>>,
}

impl<'a> BlockerGrid<'a> {
    pub fn new(blockers: &'a [Blocker], cell: f64) -> Self {
        let mut lo = DVec3::splat(f64::MAX);
        let mut hi = DVec3::splat(f64::MIN);
        for b in blockers {
            lo = lo.min(b.min);
            hi = hi.max(b.max);
        }
        if blockers.is_empty() {
            lo = DVec3::ZERO;
            hi = DVec3::ONE;
        }
        let size = (hi - lo).max(DVec3::ONE);
        let dims = [
            ((size.x / cell).ceil() as usize).clamp(1, 512),
            ((size.y / cell).ceil() as usize).clamp(1, 512),
            ((size.z / cell).ceil() as usize).clamp(1, 512),
        ];
        let mut g = Self { blockers, origin: lo, cell, dims, cells: vec![Vec::new(); dims[0] * dims[1] * dims[2]] };
        for (i, b) in blockers.iter().enumerate() {
            let (a, c) = (g.coord(b.min), g.coord(b.max));
            for x in a[0]..=c[0] {
                for y in a[1]..=c[1] {
                    for z in a[2]..=c[2] {
                        let k = g.index([x, y, z]);
                        g.cells[k].push(i as u32);
                    }
                }
            }
        }
        g
    }

    fn coord(&self, p: DVec3) -> [usize; 3] {
        let q = (p - self.origin) / self.cell;
        [
            (q.x.floor().max(0.0) as usize).min(self.dims[0] - 1),
            (q.y.floor().max(0.0) as usize).min(self.dims[1] - 1),
            (q.z.floor().max(0.0) as usize).min(self.dims[2] - 1),
        ]
    }

    fn index(&self, c: [usize; 3]) -> usize {
        (c[2] * self.dims[1] + c[1]) * self.dims[0] + c[0]
    }

    /// True when no blocker other than `skip` cuts the segment.
    pub fn clear(&self, a: DVec3, e: DVec3, skip: Option<usize>, seen: &mut Vec<u32>) -> bool {
        seen.clear();
        let len = a.distance(e);
        let steps = ((len / (self.cell * 0.5)).ceil() as usize).max(1);
        let mut last = usize::MAX;
        for s in 0..=steps {
            let p = a + (e - a) * (s as f64 / steps as f64);
            let k = self.index(self.coord(p));
            if k == last {
                continue;
            }
            last = k;
            for &i in &self.cells[k] {
                if Some(i as usize) == skip || seen.contains(&i) {
                    continue;
                }
                seen.push(i);
                if segment_hits(&self.blockers[i as usize], a, e) {
                    return false;
                }
            }
        }
        true
    }

    pub fn inside_any(&self, p: DVec3) -> bool {
        let k = self.index(self.coord(p));
        self.cells[k].iter().any(|&i| inside(&self.blockers[i as usize], p, 0.01))
    }
}

/// Eye points: above walkable floors (upward faces), at the given heights, not inside a blocker and with
/// a clear line from the floor up to the eye; plus fixed eyes (player starts, cameras).
pub fn eye_points(floors: &[Vec<DVec3>], fixed: &[DVec3], grid: &BlockerGrid<'_>, p: &VisParams) -> Vec<DVec3> {
    let mut eyes: Vec<DVec3> = fixed.to_vec();
    let mut seen = Vec::new();
    for poly in floors {
        if poly.len() < 3 {
            continue;
        }
        let mut lo = poly[0];
        let mut hi = poly[0];
        for v in poly {
            lo = lo.min(*v);
            hi = hi.max(*v);
        }
        let n = (poly[1] - poly[0]).cross(poly[2] - poly[0]).normalize_or_zero();
        if n.z.abs() < 1e-6 {
            continue;
        }
        let d = n.dot(poly[0]);
        let nx = (((hi.x - lo.x) / p.floor_step).floor() as i64).max(0);
        let ny = (((hi.y - lo.y) / p.floor_step).floor() as i64).max(0);
        for ix in 0..=nx {
            for iy in 0..=ny {
                let x = lo.x + (hi.x - lo.x) * if nx == 0 { 0.5 } else { ix as f64 / nx as f64 };
                let y = lo.y + (hi.y - lo.y) * if ny == 0 { 0.5 } else { iy as f64 / ny as f64 };
                if !point_in_poly_xy(poly, x, y) {
                    continue;
                }
                let z = (d - n.x * x - n.y * y) / n.z;
                let floor = DVec3::new(x, y, z + 1.0);
                for h in p.eye_heights {
                    let eye = DVec3::new(x, y, z + h);
                    if grid.inside_any(eye) || !grid.clear(floor, eye, None, &mut seen) {
                        break;
                    }
                    eyes.push(eye);
                }
            }
        }
    }
    eyes
}

fn point_in_poly_xy(poly: &[DVec3], x: f64, y: f64) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > y) != (b.y > y) && x < (b.x - a.x) * (y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn face_samples(poly: &[DVec3], normal: DVec3, n: usize) -> Vec<DVec3> {
    let c = poly.iter().copied().sum::<DVec3>() / poly.len() as f64;
    let mut out = vec![c];
    for v in poly {
        out.push(c + (*v - c) * 0.9);
    }
    // n x n points between the centre and each edge midpoint pair (cheap spread over convex faces).
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        for k in 1..n {
            let t = k as f64 / n as f64;
            out.push(c + ((a + (b - a) * t) - c) * 0.9);
        }
    }
    out.into_iter().map(|p| p + normal * 0.5).collect()
}

/// Candidates no eye can see: indices into `candidates`.
pub fn unseen(candidates: &[Candidate], blockers: &[Blocker], eyes: &[DVec3], p: &VisParams) -> Vec<usize> {
    let grid = BlockerGrid::new(blockers, 256.0);
    candidates
        .par_iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let samples = face_samples(&c.poly, c.normal, p.face_samples.max(1));
            let mut seen = Vec::new();
            for e in eyes {
                for s in &samples {
                    if (*e - *s).dot(c.normal) <= 0.0 {
                        continue;
                    }
                    if s.distance(*e) < p.margin {
                        return None;
                    }
                }
            }
            for e in eyes {
                for s in &samples {
                    if (*e - *s).dot(c.normal) > 0.0 && grid.clear(*s, *e, Some(c.owner), &mut seen) {
                        return None;
                    }
                }
            }
            Some(i)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxb(lo: DVec3, hi: DVec3) -> Blocker {
        Blocker {
            planes: vec![
                (DVec3::X, hi.x),
                (-DVec3::X, -lo.x),
                (DVec3::Y, hi.y),
                (-DVec3::Y, -lo.y),
                (DVec3::Z, hi.z),
                (-DVec3::Z, -lo.z),
            ],
            min: lo,
            max: hi,
        }
    }

    #[test]
    fn segment_through_box_is_blocked() {
        let b = boxb(DVec3::splat(-10.0), DVec3::splat(10.0));
        assert!(segment_hits(&b, DVec3::new(-50.0, 0.0, 0.0), DVec3::new(50.0, 0.0, 0.0)));
        assert!(!segment_hits(&b, DVec3::new(-50.0, 20.0, 0.0), DVec3::new(50.0, 20.0, 0.0)));
        // Touching the surface is not blocking.
        assert!(!segment_hits(&b, DVec3::new(-50.0, 10.0, 0.0), DVec3::new(50.0, 10.0, 0.0)));
    }

    #[test]
    fn face_behind_a_wall_is_unseen_and_close_faces_are_kept() {
        let p = NodrawMode::Smart.params().unwrap();
        // A tall wall between the eye (x=-500) and a far face looking at the eye (x=600).
        let blockers = vec![boxb(DVec3::new(0.0, -2000.0, -2000.0), DVec3::new(16.0, 2000.0, 2000.0))];
        let far = Candidate {
            owner: 99,
            side: 0,
            normal: -DVec3::X,
            poly: vec![
                DVec3::new(600.0, -32.0, -32.0),
                DVec3::new(600.0, 32.0, -32.0),
                DVec3::new(600.0, 32.0, 32.0),
                DVec3::new(600.0, -32.0, 32.0),
            ],
        };
        let near_visible = Candidate { owner: 98, side: 0, normal: DVec3::X, ..far.clone() };
        let mut open = far.clone();
        open.owner = 97;
        open.poly = open.poly.iter().map(|v| *v - DVec3::new(1100.0, 0.0, 0.0)).collect();
        open.normal = -DVec3::X;
        let eyes = vec![DVec3::new(-1000.0, 0.0, 0.0)];
        let out = unseen(&[far, near_visible, open], &blockers, &eyes, &p);
        // 0: behind the wall -> unseen. 1: faces away from the eye -> unseen. 2: in plain view -> kept.
        assert_eq!(out, vec![0, 1]);
        // Same far face but the eye inside the margin: kept.
        let eyes = vec![DVec3::new(500.0, 0.0, 0.0)];
        let blockers = vec![boxb(DVec3::new(550.0, -2000.0, -2000.0), DVec3::new(560.0, 2000.0, 2000.0))];
        let far = Candidate {
            owner: 99,
            side: 0,
            normal: -DVec3::X,
            poly: vec![
                DVec3::new(600.0, -32.0, -32.0),
                DVec3::new(600.0, 32.0, -32.0),
                DVec3::new(600.0, 32.0, 32.0),
                DVec3::new(600.0, -32.0, 32.0),
            ],
        };
        assert!(unseen(&[far], &blockers, &eyes, &p).is_empty());
    }

    #[test]
    fn eyes_stand_on_floors_and_stop_under_ceilings() {
        let p = NodrawMode::Smart.params().unwrap();
        let ceiling = vec![boxb(DVec3::new(-100.0, -100.0, 80.0), DVec3::new(100.0, 100.0, 96.0))];
        let grid = BlockerGrid::new(&ceiling, 256.0);
        let floor = vec![vec![
            DVec3::new(-40.0, -40.0, 0.0),
            DVec3::new(40.0, -40.0, 0.0),
            DVec3::new(40.0, 40.0, 0.0),
            DVec3::new(-40.0, 40.0, 0.0),
        ]];
        let eyes = eye_points(&floor, &[], &grid, &p);
        assert!(!eyes.is_empty());
        assert!(eyes.iter().all(|e| e.z < 80.0));
    }
}
