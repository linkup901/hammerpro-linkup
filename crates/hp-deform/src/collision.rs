//! Collision for deformed props: each convex piece is cut into the slabs between the cut planes;
//! the caller deforms each slab's points and wraps them in a new convex hull (one hull per piece per
//! segment). The slab of a convex piece is convex, so its corners are the piece's vertices inside
//! the slab plus the crossings of the piece's edges with the two slab planes.

use std::collections::HashSet;

use glam::DVec3;

/// Points of the part of a convex piece (given by its hull triangles) between `lo` and `hi` along
/// `axis` (`None` = unbounded). Empty when the piece misses the slab or is flat in it.
pub fn clip_slab(tris: &[[DVec3; 3]], axis: DVec3, lo: Option<f64>, hi: Option<f64>) -> Vec<DVec3> {
    let key = |p: DVec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
    let inside = |p: DVec3| {
        let d = p.dot(axis);
        lo.is_none_or(|l| d >= l - 1e-9) && hi.is_none_or(|h| d <= h + 1e-9)
    };
    let mut out: Vec<DVec3> = Vec::new();
    let mut seen: HashSet<[u64; 3]> = HashSet::new();
    let mut push = |p: DVec3, out: &mut Vec<DVec3>| {
        if seen.insert(key(p)) {
            out.push(p);
        }
    };
    let mut edges: HashSet<([u64; 3], [u64; 3])> = HashSet::new();
    for t in tris {
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            if inside(a) {
                push(a, &mut out);
            }
            let (ka, kb) = (key(a), key(b));
            let e = if ka <= kb { (ka, kb) } else { (kb, ka) };
            if !edges.insert(e) {
                continue;
            }
            for plane in [lo, hi].into_iter().flatten() {
                let (da, db) = (a.dot(axis) - plane, b.dot(axis) - plane);
                if (da < 0.0) != (db < 0.0) && (da - db).abs() > 1e-12 {
                    let p = a + (b - a) * (da / (da - db));
                    if inside(p) {
                        push(p, &mut out);
                    }
                }
            }
        }
    }
    out
}

/// Splits every piece at every plane: for each piece, one point set per non-empty segment.
/// Returns (piece index, segment index, points).
pub fn segment_pieces(pieces: &[Vec<[DVec3; 3]>], axis: DVec3, planes: &[f64]) -> Vec<(usize, usize, Vec<DVec3>)> {
    let mut sorted: Vec<f64> = planes.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted.dedup();
    let mut out = Vec::new();
    for (pi, tris) in pieces.iter().enumerate() {
        for s in 0..=sorted.len() {
            let lo = s.checked_sub(1).map(|i| sorted[i]);
            let hi = sorted.get(s).copied();
            let pts = clip_slab(tris, axis, lo, hi);
            if pts.len() >= 4 {
                out.push((pi, s, pts));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_tris(min: DVec3, max: DVec3) -> Vec<[DVec3; 3]> {
        let c = |i: usize| {
            DVec3::new(
                if i & 1 != 0 { max.x } else { min.x },
                if i & 2 != 0 { max.y } else { min.y },
                if i & 4 != 0 { max.z } else { min.z },
            )
        };
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        quads.iter().flat_map(|q| [[c(q[0]), c(q[1]), c(q[2])], [c(q[0]), c(q[2]), c(q[3])]]).collect()
    }

    #[test]
    fn a_box_splits_into_slabs_with_eight_corners_each() {
        let b = box_tris(DVec3::new(-1.0, -10.0, -1.0), DVec3::new(1.0, 10.0, 1.0));
        let segs = segment_pieces(&[b], DVec3::Y, &[-5.0, 0.0, 5.0, 50.0]);
        assert_eq!(segs.len(), 4, "the plane past the end adds nothing");
        for (_, _, pts) in &segs {
            // Box corners plus diagonal crossings: at least the 8 slab corners.
            let ys: Vec<f64> = pts.iter().map(|p| p.y).collect();
            let lo = ys.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            assert!(hi - lo >= 5.0 - 1e-9);
            assert!(pts.iter().filter(|p| p.x.abs() == 1.0 && p.z.abs() == 1.0).count() >= 8);
        }
    }
}
