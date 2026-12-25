use glam::DVec3;

pub(super) type Tri = [DVec3; 3];

/// Closest point of a triangle to `p` (Ericson, Real-Time Collision Detection 5.1.5).
pub(super) fn closest_on_tri(p: DVec3, t: &Tri) -> DVec3 {
    let [a, b, c] = *t;
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let den = d1 - d3;
        return if den > 0.0 { a + ab * (d1 / den) } else { a };
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let den = d2 - d6;
        return if den > 0.0 { a + ac * (d2 / den) } else { a };
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let den = (d4 - d3) + (d5 - d6);
        return if den > 0.0 { b + (c - b) * ((d4 - d3) / den) } else { b };
    }
    let den = va + vb + vc;
    if den.abs() < 1e-300 {
        return a;
    }
    a + ab * (vb / den) + ac * (vc / den)
}

/// Closest points of two segments.
pub(super) fn closest_segments(p1: DVec3, q1: DVec3, p2: DVec3, q2: DVec3) -> (DVec3, DVec3) {
    let (d1, d2, r) = (q1 - p1, q2 - p2, p1 - p2);
    let (a, e, f) = (d1.length_squared(), d2.length_squared(), d2.dot(r));
    let (s, t);
    if a <= 1e-18 && e <= 1e-18 {
        return (p1, p2);
    }
    if a <= 1e-18 {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = d1.dot(r);
        if e <= 1e-18 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = d1.dot(d2);
            let den = a * e - b * b;
            let mut s0 = if den > 1e-12 * a * e { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
            let mut t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t0 = 0.0;
                s0 = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t0 = 1.0;
                s0 = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = s0;
            t = t0;
        }
    }
    (p1 + d1 * s, p2 + d2 * t)
}

fn normal(t: &Tri) -> DVec3 {
    (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero()
}

/// Where the segment goes through the triangle, if it does.
pub(super) fn segment_through(a: DVec3, b: DVec3, t: &Tri) -> Option<DVec3> {
    let n = normal(t);
    if n == DVec3::ZERO {
        return None;
    }
    let (da, db) = ((a - t[0]).dot(n), (b - t[0]).dot(n));
    if (da > 0.0) == (db > 0.0) || da == db {
        return None;
    }
    let p = a + (b - a) * (da / (da - db));
    (0..3).all(|k| (t[(k + 1) % 3] - t[k]).cross(p - t[k]).dot(n) >= 0.0).then_some(p)
}

/// Shortest distance of two triangles, squared, with the points; 0 when they cross.
pub(super) fn tri_tri(x: &Tri, y: &Tri) -> (f64, DVec3, DVec3) {
    let mut best = (f64::INFINITY, x[0], y[0]);
    let mut take = |p: DVec3, q: DVec3| {
        let d = p.distance_squared(q);
        if d < best.0 {
            best = (d, p, q);
        }
    };
    for k in 0..3 {
        take(x[k], closest_on_tri(x[k], y));
        take(closest_on_tri(y[k], x), y[k]);
    }
    for i in 0..3 {
        for j in 0..3 {
            let (p, q) = closest_segments(x[i], x[(i + 1) % 3], y[j], y[(j + 1) % 3]);
            take(p, q);
        }
    }
    if best.0 > 0.0 {
        for k in 0..3 {
            if let Some(p) =
                segment_through(x[k], x[(k + 1) % 3], y).or_else(|| segment_through(y[k], y[(k + 1) % 3], x))
            {
                return (0.0, p, p);
            }
        }
    }
    best
}

/// The segment where two triangles cross, when both really go through each other's plane.
pub(super) fn cross_segment(x: &Tri, y: &Tri) -> Option<[DVec3; 2]> {
    let mut pts: Vec<DVec3> = Vec::new();
    for k in 0..3 {
        pts.extend(segment_through(x[k], x[(k + 1) % 3], y));
        pts.extend(segment_through(y[k], y[(k + 1) % 3], x));
    }
    let mut best: Option<(f64, [DVec3; 2])> = None;
    for i in 0..pts.len() {
        for j in i + 1..pts.len() {
            let d = pts[i].distance_squared(pts[j]);
            if best.is_none_or(|b| d > b.0) {
                best = Some((d, [pts[i], pts[j]]));
            }
        }
    }
    best.filter(|b| b.0 > 1e-10).map(|b| b.1)
}

/// The angle of a triangle at the corner, edge or inside where `p` lies: the weight of its
/// normal when several triangles meet there.
pub(super) fn corner_weight(p: DVec3, t: &Tri) -> f64 {
    for k in 0..3 {
        if p.distance_squared(t[k]) < 1e-10 {
            let u = (t[(k + 1) % 3] - t[k]).normalize_or_zero();
            let v = (t[(k + 2) % 3] - t[k]).normalize_or_zero();
            return u.dot(v).clamp(-1.0, 1.0).acos();
        }
    }
    std::f64::consts::PI
}

/// Splits a convex polygon by a plane: the part in front (>= 0) and the part behind.
pub(super) fn split(poly: &[DVec3], n: DVec3, d: f64, eps: f64) -> (Vec<DVec3>, Vec<DVec3>) {
    let (mut front, mut back) = (Vec::with_capacity(poly.len() + 1), Vec::with_capacity(poly.len() + 1));
    let h: Vec<f64> = poly.iter().map(|p| p.dot(n) - d).collect();
    if h.iter().all(|x| *x >= -eps) {
        return (poly.to_vec(), back);
    }
    if h.iter().all(|x| *x <= eps) {
        return (front, poly.to_vec());
    }
    for i in 0..poly.len() {
        let j = (i + 1) % poly.len();
        if h[i] >= -eps {
            front.push(poly[i]);
        }
        if h[i] <= eps {
            back.push(poly[i]);
        }
        if (h[i] > eps && h[j] < -eps) || (h[i] < -eps && h[j] > eps) {
            let p = poly[i] + (poly[j] - poly[i]) * (h[i] / (h[i] - h[j]));
            front.push(p);
            back.push(p);
        }
    }
    (front, back)
}
