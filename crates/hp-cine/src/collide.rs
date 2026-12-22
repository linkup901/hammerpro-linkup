//! Camera path collisions (stage 8): the "nudge path out of collisions" helper. The app gives a distance query
//! (distance from a point to the nearest visible surface, and the direction away from it), which can test
//! brushes, displacements and real prop meshes; this module moves keyframes until the sampled path keeps a
//! clearance, and reports what it could not fix.

use glam::DVec3;

use crate::path::Shot;

/// Nearest surface to a point: (distance, unit direction from the surface to the point).
pub type Nearest<'a> = &'a dyn Fn(DVec3) -> Option<(f64, DVec3)>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NudgeReport {
    /// Keyframe index and how far it moved.
    pub moved: Vec<(usize, DVec3)>,
    /// Path samples (shot time) still closer than the clearance after the last pass.
    pub still_close: Vec<f64>,
    pub passes: usize,
}

/// Moves keyframes so every sample of the path (and every keyframe) stays at least `clearance` units from
/// surfaces. A close sample pushes the two keyframes around it out along the surface normal, weighted by how
/// near in time each is. Repeats up to `max_passes`; never moves a key more than `max_move` units in total.
pub fn nudge_path(shot: &mut Shot, clearance: f64, nearest: Nearest<'_>, samples: usize, max_passes: usize, max_move: f64) -> NudgeReport {
    let mut report = NudgeReport::default();
    let n = shot.keyframes.len();
    if n == 0 {
        return report;
    }
    let origin: Vec<DVec3> = shot.keyframes.iter().map(|k| k.position).collect();
    let samples = samples.max(2);
    // Distance queries are costly on a big map (thousands of rays), so a point is only asked again when it
    // moved far enough since its last answer that it could now be inside the clearance (the distance to a
    // surface changes by at most how far the point moved). `None` counts as far away (beyond the query range).
    let mut cache: std::collections::HashMap<usize, (DVec3, Option<(f64, DVec3)>)> = std::collections::HashMap::new();
    let mut nearest_cached = |slot: usize, p: DVec3| -> Option<(f64, DVec3)> {
        if let Some((at, answer)) = cache.get(&slot) {
            let moved = (p - *at).length();
            let known = answer.map_or(clearance * 2.0, |(d, _)| d);
            if moved == 0.0 {
                return *answer;
            }
            if known - moved >= clearance {
                return None;
            }
        }
        let answer = nearest(p);
        cache.insert(slot, (p, answer));
        answer
    };
    let nearest = &mut nearest_cached;
    for pass in 0..max_passes.max(1) {
        report.passes = pass + 1;
        let mut push = vec![DVec3::ZERO; n];
        let mut weight = vec![0.0f64; n];
        let mut any = false;
        // Keyframes themselves.
        for (i, k) in shot.keyframes.iter().enumerate() {
            if let Some((d, dir)) = nearest(1_000_000 + i, k.position)
                && d < clearance
            {
                push[i] += dir * (clearance - d) * 1.05;
                weight[i] += 1.0;
                any = true;
            }
        }
        // Path samples between keyframes.
        let dur = shot.duration();
        let times: Vec<f64> = shot.keyframes.iter().map(|k| k.time).collect();
        for s in 0..samples {
            let t = dur * s as f64 / (samples - 1) as f64;
            let p = shot.sample(t).pos;
            let Some((d, dir)) = nearest(s, p) else { continue };
            if d >= clearance {
                continue;
            }
            any = true;
            let j = times.partition_point(|x| *x <= t).clamp(1, n.max(2) - 1);
            let (a, b) = if n == 1 { (0, 0) } else { (j - 1, j) };
            let span = (times[b] - times[a]).max(1e-9);
            let u = ((t - times[a]) / span).clamp(0.0, 1.0);
            let amount = dir * (clearance - d) * 1.05;
            push[a] += amount * (1.0 - u);
            weight[a] += 1.0 - u;
            if b != a {
                push[b] += amount * u;
                weight[b] += u;
            }
        }
        if !any {
            break;
        }
        let mut shifted = 0.0;
        for i in 0..n {
            if weight[i] <= 1e-9 {
                continue;
            }
            let step = push[i] / weight[i].max(1.0);
            let k = &mut shot.keyframes[i];
            let mut total = k.position + step - origin[i];
            if total.length() > max_move {
                total = total.normalize_or_zero() * max_move;
            }
            let before = k.position;
            k.position = origin[i] + total;
            shifted += (k.position - before).length();
        }
        // Keys held at max_move (or pushed back and forth by the same spots) no longer change anything.
        if shifted < 0.25 {
            break;
        }
    }
    let dur = shot.duration();
    report.still_close = (0..samples)
        .map(|s| dur * s as f64 / (samples - 1) as f64)
        .enumerate()
        .filter(|(s, t)| nearest(*s, shot.sample(*t).pos).is_some_and(|(d, _)| d < clearance * 0.999))
        .map(|(_, t)| t)
        .collect();
    report.moved = shot
        .keyframes
        .iter()
        .enumerate()
        .filter_map(|(i, k)| {
            let d = k.position - origin[i];
            (d.length() > 1e-6).then_some((i, d))
        })
        .collect();
    report
}

/// Ray against a triangle (Moller-Trumbore): distance along the ray, if hit within `max`.
pub fn ray_triangle(o: DVec3, d: DVec3, a: DVec3, b: DVec3, c: DVec3, max: f64) -> Option<f64> {
    let e1 = b - a;
    let e2 = c - a;
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 1e-6 && t <= max).then_some(t)
}

/// Closest point on a triangle to `p`.
pub fn closest_on_triangle(p: DVec3, a: DVec3, b: DVec3, c: DVec3) -> DVec3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    a + ab * (vb * denom) + ac * (vc * denom)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::{Interp, Keyframe};

    #[test]
    fn nudge_moves_a_path_out_of_a_pillar() {
        // A pillar (infinite vertical cylinder, radius 32) at the origin; the path goes straight through it.
        let pillar = |p: DVec3| {
            let h = DVec3::new(p.x, p.y, 0.0);
            let r = h.length();
            let dir = if r < 1e-6 { DVec3::Y } else { h / r };
            Some(((r - 32.0).max(0.0), dir))
        };
        let mut s = Shot::new("s", "s");
        s.interpolation = Interp::CatmullRom;
        s.keyframes = vec![
            Keyframe { time: 0.0, position: DVec3::new(-300.0, 5.0, 64.0), ..Keyframe::default() },
            Keyframe { time: 2.0, position: DVec3::new(0.0, 5.0, 64.0), ..Keyframe::default() },
            Keyframe { time: 4.0, position: DVec3::new(300.0, 5.0, 64.0), ..Keyframe::default() },
        ];
        let before = (0..=40).filter(|i| pillar(s.sample(*i as f64 * 0.1).pos).unwrap().0 < 16.0).count();
        assert!(before > 0);
        let r = nudge_path(&mut s, 16.0, &pillar, 64, 12, 256.0);
        assert!(r.still_close.is_empty(), "{r:?}");
        assert!(r.moved.iter().any(|(i, _)| *i == 1), "the middle key moved");
        for i in 0..=40 {
            assert!(pillar(s.sample(i as f64 * 0.1).pos).unwrap().0 >= 15.9);
        }
        // Deterministic.
        let mut s2 = s.clone();
        s2.keyframes[1].position = DVec3::new(0.0, 5.0, 64.0);
        s2.keyframes[0].position = DVec3::new(-300.0, 5.0, 64.0);
        s2.keyframes[2].position = DVec3::new(300.0, 5.0, 64.0);
        let mut s3 = s2.clone();
        nudge_path(&mut s2, 16.0, &pillar, 64, 12, 256.0);
        nudge_path(&mut s3, 16.0, &pillar, 64, 12, 256.0);
        assert_eq!(s2, s3);
        // A clear path is left alone.
        let far = |_: DVec3| Some((1000.0, DVec3::Z));
        let mut s4 = s3.clone();
        let r = nudge_path(&mut s4, 16.0, &far, 32, 4, 100.0);
        assert!(r.moved.is_empty() && s4 == s3);
    }

    #[test]
    fn triangle_queries() {
        let (a, b, c) = (DVec3::ZERO, DVec3::X * 10.0, DVec3::Y * 10.0);
        assert_eq!(ray_triangle(DVec3::new(1.0, 1.0, 5.0), -DVec3::Z, a, b, c, 100.0), Some(5.0));
        assert_eq!(ray_triangle(DVec3::new(9.0, 9.0, 5.0), -DVec3::Z, a, b, c, 100.0), None);
        assert_eq!(closest_on_triangle(DVec3::new(1.0, 1.0, 3.0), a, b, c), DVec3::new(1.0, 1.0, 0.0));
        assert_eq!(closest_on_triangle(DVec3::new(-5.0, -5.0, 0.0), a, b, c), a);
        let e = closest_on_triangle(DVec3::new(10.0, 10.0, 0.0), a, b, c);
        assert!((e - DVec3::new(5.0, 5.0, 0.0)).length() < 1e-9);
    }
}
