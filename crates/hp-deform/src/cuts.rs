//! Cut planes for a deform: how many, where, and what they cost.
//!
//! Bend: segments n = ceil(|θ| / tolerance), raised so the sagitta (chord error) at the outer
//! radius R_out * (1 - cos(α/2)) stays under `sagitta`. Planes are spread evenly over [lo, hi]
//! (constant curvature: even spacing is optimal), including lo and hi themselves where the bend
//! starts and stops. A plane within 15 % of a spacing of an existing vertex ring snaps onto that
//! ring (the modeller's own loops are reused, no slivers). Taper and scale are linear along the
//! axis: they add no cuts except at the limits when those lie inside the model.

use glam::DVec3;

use crate::limits;
use crate::math::Prepared;
use crate::params::DeformParams;

/// Most segments one deform may ask for.
pub const MAX_SEGMENTS: usize = 512;
/// A plane snaps to an existing vertex ring within this part of a spacing.
pub const SNAP_FRACTION: f64 = 0.15;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CutPlan {
    /// Plane positions along the deform axis, model units (absolute model coordinate on that axis).
    pub planes: Vec<f64>,
    /// Bend segments over [lo, hi] (0 without bend).
    pub segments: usize,
    /// Degrees per segment actually used (bigger than the asked tolerance when over budget).
    pub effective_tolerance: f64,
    /// Planes moved onto an existing vertex ring.
    pub reused: usize,
    /// Triangles before and (estimated) after slicing.
    pub triangles: usize,
    pub estimate: usize,
    /// Triangle budget used.
    pub budget: usize,
    /// True when the tolerance was raised to stay in budget.
    pub over_budget: bool,
    /// Distance under which a vertex counts as lying on a plane (slicers use the same value).
    pub snap: f64,
    /// Why the cut count is what it is ("angle", "sagitta", "budget", "none").
    pub reason: &'static str,
}

impl CutPlan {
    /// Signature of the slicing (planes rounded to 1/1024 unit): re-slice only when it changes.
    pub fn signature(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for p in &self.planes {
            for b in ((p * 1024.0).round() as i64).to_le_bytes() {
                h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        h
    }
}

/// The default budget for a model of `triangles` triangles.
pub fn default_budget(triangles: usize) -> usize {
    limits::DEFAULT_BUDGET.max(triangles * 2).min(limits::MAX_STUDIO_TRIANGLES)
}

/// Plans the cuts of `params` for a mesh (model-space positions, triangles as position indices).
/// `budget` 0 means [`default_budget`].
pub fn plan_cuts(params: &DeformParams, positions: &[DVec3], tris: &[[u32; 3]], budget: usize) -> CutPlan {
    let p = params.clamped();
    let prep = Prepared::new(&p);
    let a = prep.a;
    let budget = if budget == 0 { default_budget(tris.len()) } else { budget.min(limits::MAX_STUDIO_TRIANGLES) };
    let mut plan = CutPlan { triangles: tris.len(), estimate: tris.len(), budget, reason: "none", ..Default::default() };
    if positions.is_empty() {
        return plan;
    }
    let (mut amin, mut amax) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in positions {
        amin = amin.min(v[a]);
        amax = amax.max(v[a]);
    }
    plan.snap = snap_distance(amax - amin);
    let lo = p.center[a] + p.lo;
    let hi = p.center[a] + p.hi;
    let mut rings: Vec<f64> = positions.iter().map(|v| v[a]).collect();
    rings.sort_by(f64::total_cmp);
    rings.dedup_by(|x, y| (*x - *y).abs() < 1e-6);

    let wanted = |n: usize| -> Vec<f64> {
        if n == 0 {
            if p.taper.abs() > 1e-9 { vec![lo, hi] } else { Vec::new() }
        } else {
            (0..=n).map(|i| lo + (hi - lo) * i as f64 / n as f64).collect()
        }
    };
    let mut n = 0usize;
    if p.has_bend() {
        let theta = p.bend.abs();
        let by_angle = (theta / p.tolerance).ceil() as usize;
        let mut by_sag = 0usize;
        if p.sagitta > 0.0 {
            // Outer radius: arc radius plus the farthest reach on the inner side of the neutral line.
            let len = (prep.hi - prep.lo).max(1e-9);
            let r = len / theta.to_radians();
            let reach = positions
                .iter()
                .map(|v| {
                    let q = prep.to_frame(*v - p.center);
                    (q.y * prep.scale.y).abs()
                })
                .fold(0.0, f64::max);
            let r_out = r + reach;
            if r_out > p.sagitta {
                let alpha = 2.0 * (1.0 - p.sagitta / r_out).clamp(-1.0, 1.0).acos();
                if alpha > 1e-9 {
                    by_sag = (theta.to_radians() / alpha).ceil() as usize;
                }
            }
        }
        n = by_angle.max(by_sag).clamp(1, MAX_SEGMENTS);
        plan.reason = if by_sag > by_angle { "sagitta" } else { "angle" };
    }
    loop {
        let raw = wanted(n);
        let spacing = if n > 0 { (hi - lo) / n as f64 } else { hi - lo };
        let (planes, reused) = snap_planes(&raw, &rings, spacing * SNAP_FRACTION, amin, amax);
        let estimate = sliced_count(positions, tris, prep_axis(a), &planes, plan.snap);
        plan.planes = planes;
        plan.reused = reused;
        plan.estimate = estimate;
        plan.segments = n;
        if estimate <= budget || n <= 1 {
            break;
        }
        // Over budget: fewer segments, scaled by how far over we are.
        let ratio = (budget.saturating_sub(tris.len()) as f64 / estimate.saturating_sub(tris.len()).max(1) as f64).clamp(0.05, 0.95);
        n = ((n as f64 * ratio).floor() as usize).max(1).min(n - 1);
        plan.over_budget = true;
        plan.reason = "budget";
    }
    plan.effective_tolerance = if n > 0 { p.bend.abs() / n as f64 } else { 0.0 };
    plan
}

/// Moves planes onto existing rings within `eps`, drops planes outside the mesh or duplicated.
fn snap_planes(raw: &[f64], rings: &[f64], eps: f64, amin: f64, amax: f64) -> (Vec<f64>, usize) {
    let mut out: Vec<f64> = Vec::with_capacity(raw.len());
    let mut reused = 0;
    for &x in raw {
        let i = rings.partition_point(|r| *r < x);
        let near = [i.checked_sub(1), Some(i)]
            .into_iter()
            .flatten()
            .filter_map(|j| rings.get(j))
            .copied()
            .min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs()));
        let x = match near {
            Some(r) if (r - x).abs() <= eps => {
                reused += 1;
                r
            }
            _ => x,
        };
        // A plane on or outside the extent cuts nothing.
        if x <= amin + 1e-6 || x >= amax - 1e-6 {
            continue;
        }
        if out.last().is_some_and(|l| (x - l).abs() < 1e-6) {
            continue;
        }
        out.push(x);
    }
    (out, reused)
}

/// Snap distance for a model `extent` units long along the deform axis.
pub fn snap_distance(extent: f64) -> f64 {
    (extent.abs() * 1e-4).clamp(1e-4, 0.05)
}

fn prep_axis(a: usize) -> DVec3 {
    let mut v = DVec3::ZERO;
    v[a] = 1.0;
    v
}

#[derive(Clone, Copy)]
struct Pos(DVec3);

impl crate::slice::SliceVertex for Pos {
    fn pos(&self) -> DVec3 {
        self.0
    }
    fn lerp(&self, _o: &Self, _t: f64, pos: DVec3) -> Self {
        Pos(pos)
    }
}

/// Exact triangle count after slicing (positions only, same slicer and snap as the real cut).
fn sliced_count(positions: &[DVec3], tris: &[[u32; 3]], axis: DVec3, planes: &[f64], snap: f64) -> usize {
    if planes.is_empty() {
        return tris.len();
    }
    let n = positions.len() as u32;
    let mesh = crate::slice::SliceMesh {
        verts: positions.iter().map(|p| Pos(*p)).collect(),
        tris: tris.iter().filter(|t| t.iter().all(|&i| i < n)).copied().collect(),
        groups: Vec::new(),
    };
    crate::slice::slice(&mesh, axis, planes, snap).0.tris.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::Axis;

    /// A box 4 x 100 x 4 along y with rings at y = -50 and 50 only (12 triangles).
    fn beam() -> (Vec<DVec3>, Vec<[u32; 3]>) {
        let mut v = Vec::new();
        for &y in &[-50.0, 50.0] {
            for &(x, z) in &[(-2.0, -2.0), (2.0, -2.0), (2.0, 2.0), (-2.0, 2.0)] {
                v.push(DVec3::new(x, y, z));
            }
        }
        let quads = [[0, 1, 2, 3], [4, 7, 6, 5], [0, 4, 5, 1], [1, 5, 6, 2], [2, 6, 7, 3], [3, 7, 4, 0]];
        let t = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        (v, t)
    }

    #[test]
    fn ninety_degrees_at_default_tolerance_gives_twelve_segments() {
        let (v, t) = beam();
        let p = DeformParams { axis: Axis::Y, bend_axis: Axis::X, lo: -25.0, hi: 25.0, bend: 90.0, sagitta: 0.0, ..Default::default() };
        let plan = plan_cuts(&p, &v, &t, 0);
        assert_eq!(plan.segments, 12);
        assert_eq!(plan.planes.len(), 13, "lo, hi and 11 inner planes");
        assert!((plan.effective_tolerance - 7.5).abs() < 1e-9);
        assert_eq!(plan.reason, "angle");
        assert!(plan.estimate >= 12 + 13 * 16, "{}", plan.estimate);
    }

    #[test]
    fn sagitta_adds_segments_for_big_radii() {
        let (v, t) = beam();
        let p = DeformParams { axis: Axis::Y, bend_axis: Axis::X, lo: -50.0, hi: 50.0, bend: 90.0, sagitta: 0.01, ..Default::default() };
        let plan = plan_cuts(&p, &v, &t, 0);
        assert_eq!(plan.reason, "sagitta");
        assert!(plan.segments > 12);
    }

    #[test]
    fn planes_snap_to_existing_rings_and_budget_raises_tolerance() {
        let (v, t) = beam();
        // Limits on the end rings: the end planes are dropped (they cut nothing).
        let p = DeformParams { axis: Axis::Y, bend_axis: Axis::X, lo: -49.0, hi: 49.0, bend: 90.0, sagitta: 0.0, ..Default::default() };
        let plan = plan_cuts(&p, &v, &t, 0);
        assert_eq!(plan.reused, 2);
        assert_eq!(plan.planes.len(), 11);
        let tight = plan_cuts(&p, &v, &t, 80);
        assert!(tight.over_budget && tight.estimate <= 80 && tight.effective_tolerance > 7.5, "{tight:?}");
    }

    #[test]
    fn taper_cuts_only_at_limits_inside_the_model() {
        let (v, t) = beam();
        let p = DeformParams { axis: Axis::Y, lo: -10.0, hi: 10.0, taper: 0.5, ..Default::default() };
        assert_eq!(plan_cuts(&p, &v, &t, 0).planes, vec![-10.0, 10.0]);
        let scale = DeformParams { scale: DVec3::new(1.0, 2.0, 1.0), ..Default::default() };
        assert!(plan_cuts(&scale, &v, &t, 0).planes.is_empty());
    }
}
