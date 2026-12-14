//! The deform function and its Jacobian, in the model's local space.
//!
//! Frame: a = deform axis, b = bend axis (times its sign), c = the third axis, relative to `center`.
//! Stages, in order:
//! 1. scale: (a, b, c) *= (sa, sb, sc); the limits scale with a: lo' = lo*sa, hi' = hi*sa.
//! 2. taper: k = 1 + taper * clamp((a - lo') / (hi' - lo'), 0, 1); b *= k, c *= k.
//! 3. twist (when the angle is not 0): the cross section (b, c) turns about the axis by
//!    phi(a) = Phi * clamp((a - lo') / (hi' - lo'), 0, 1): nothing before lo, a rigid turn by the
//!    whole angle beyond hi (the same range and carry-over as the bend). Jacobian: the rotation plus
//!    the shear column phi' * (-z', y') along a inside the range. Right-handed about +axis in model
//!    space (the frame's handedness is folded into the angle).
//! 4. bend (when the angle is not 0): the span [lo', hi'] is laid on a circular arc of angle θ and
//!    radius R = (hi' - lo') / |θ| whose centre is R away from the neutral line (b = 0) at a = lo',
//!    on the bend side. a is clamped into the span; the clamped-off distance carries on straight along
//!    the arc's end tangent, so the parts beyond the limits stay rigid. Points before lo stay put.
//!
//! WGSL twin: deform.wgsl. Keep both in step (hp-render tests compare them on random points).

use glam::{DMat3, DVec3};

use crate::params::DeformParams;

const BEND_EPS: f64 = 1e-6;

/// Prepared parameters (frame order, radians, scaled limits).
#[derive(Clone, Copy, Debug)]
pub struct Prepared {
    pub a: usize,
    pub b: usize,
    pub c: usize,
    pub sign: f64,
    pub center: DVec3,
    pub scale: DVec3,
    pub lo: f64,
    pub hi: f64,
    pub taper: f64,
    pub theta: f64,
    /// Twist over the range, radians, in the frame's handedness.
    pub twist: f64,
    /// Twist pivot in frame coordinates (b, c), before scale and taper.
    pub pivot: (f64, f64),
}

impl Prepared {
    pub fn new(p: &DeformParams) -> Self {
        let p = p.clamped();
        let (a, b, c, sign) = p.frame();
        let scale = DVec3::new(p.scale[a], p.scale[b], p.scale[c]);
        Self {
            a,
            b,
            c,
            sign,
            center: p.center,
            scale,
            lo: p.lo * scale.x,
            hi: p.hi * scale.x,
            taper: p.taper,
            theta: p.bend.to_radians(),
            twist: p.twist.to_radians() * p.frame_handedness(),
            pivot: (p.twist_pivot[b] * sign, p.twist_pivot[c]),
        }
    }

    /// Model point or direction to frame coordinates (no translation).
    pub fn to_frame(&self, v: DVec3) -> DVec3 {
        DVec3::new(v[self.a], v[self.b] * self.sign, v[self.c])
    }

    pub fn from_frame(&self, q: DVec3) -> DVec3 {
        let mut v = DVec3::ZERO;
        v[self.a] = q.x;
        v[self.b] = q.y * self.sign;
        v[self.c] = q.z;
        v
    }

    fn span(&self) -> f64 {
        (self.hi - self.lo).max(1e-9)
    }

    /// Deform in frame coordinates, returning the point and the Jacobian.
    pub fn eval_frame(&self, q: DVec3) -> (DVec3, DMat3) {
        let s = self.scale;
        let (x, y0, z0) = (q.x * s.x, q.y * s.y, q.z * s.z);
        let js = DMat3::from_diagonal(s);
        let len = self.span();
        let u = ((x - self.lo) / len).clamp(0.0, 1.0);
        let k = 1.0 + self.taper * u;
        let dk = if x > self.lo && x < self.hi { self.taper / len } else { 0.0 };
        let (mut y, mut z) = (y0 * k, z0 * k);
        // Columns of the taper Jacobian: d/dx, d/dy, d/dz.
        let jt = DMat3::from_cols(DVec3::new(1.0, dk * y0, dk * z0), DVec3::new(0.0, k, 0.0), DVec3::new(0.0, 0.0, k));
        let mut j = jt * js;
        if self.twist.abs() > BEND_EPS {
            // The pivot is scaled and tapered with the model, so it stays on the same material line.
            let (py, pz) = (self.pivot.0 * s.y * k, self.pivot.1 * s.z * k);
            let (dpy, dpz) = (self.pivot.0 * s.y * dk, self.pivot.1 * s.z * dk);
            let phi = self.twist * u;
            let dphi = if x > self.lo && x < self.hi { self.twist / len } else { 0.0 };
            let (sp, cp) = phi.sin_cos();
            let (yr, zr) = (cp * (y - py) - sp * (z - pz), sp * (y - py) + cp * (z - pz));
            // Columns d/dx, d/dy, d/dz of the twist (x moves the pivot under a taper).
            let jw = DMat3::from_cols(
                DVec3::new(1.0, dpy * (1.0 - cp) + sp * dpz - dphi * zr, dpz * (1.0 - cp) - sp * dpy + dphi * yr),
                DVec3::new(0.0, cp, sp),
                DVec3::new(0.0, -sp, cp),
            );
            j = jw * j;
            y = py + yr;
            z = pz + zr;
        }
        if self.theta.abs() <= BEND_EPS {
            return (DVec3::new(x, y, z), j);
        }
        let sg = self.theta.signum();
        y *= sg;
        let kappa = self.theta.abs() / len;
        let xc = x.clamp(self.lo, self.hi);
        let cut = x - xc;
        let th = (xc - self.lo) * kappa;
        let (sn, cs) = th.sin_cos();
        let h = xc - self.lo;
        // r*sin(th) and r*(1-cos(th)) written as h*sin(th)/th and h*(1-cos(th))/th: no cancellation
        // when the radius is huge (tiny angles), important for the f32 twin.
        let (s_th, c_th) = arc_ratios(th, sn, cs);
        let xo = self.lo + h * s_th - sn * y + cs * cut;
        let yo = h * c_th + cs * y + sn * cut;
        let inside = x > self.lo && x < self.hi;
        let stretch = if inside { 1.0 - kappa * y } else { 1.0 };
        // Bend Jacobian (mirrored frame), columns d/dx, d/dy, d/dz.
        let jb = DMat3::from_cols(DVec3::new(cs * stretch, sn * stretch, 0.0), DVec3::new(-sn, cs, 0.0), DVec3::Z);
        let m = DMat3::from_diagonal(DVec3::new(1.0, sg, 1.0));
        j = m * jb * m * j;
        (DVec3::new(xo, yo * sg, z), j)
    }

    /// Deformed model-space point.
    pub fn point(&self, p: DVec3) -> DVec3 {
        let q = self.to_frame(p - self.center);
        self.center + self.from_frame(self.eval_frame(q).0)
    }

    /// Deformed point, normal (inverse-transpose Jacobian, normalized) and tangent (Jacobian).
    pub fn apply(&self, p: DVec3, n: DVec3, t: DVec3) -> (DVec3, DVec3, DVec3) {
        let q = self.to_frame(p - self.center);
        let (out, j) = self.eval_frame(q);
        let cof = cofactor(&j);
        let det = j.determinant();
        let nf = cof * self.to_frame(n) * det.signum();
        let tf = j * self.to_frame(t);
        let n2 = self.from_frame(nf).try_normalize().unwrap_or(n);
        let t2 = self.from_frame(tf).try_normalize().unwrap_or(t);
        (self.center + self.from_frame(out), n2, t2)
    }

    /// Jacobian in model space (for tests and bounds work).
    pub fn jacobian(&self, p: DVec3) -> DMat3 {
        let q = self.to_frame(p - self.center);
        let (_, j) = self.eval_frame(q);
        let f = DMat3::from_cols(self.to_frame(DVec3::X), self.to_frame(DVec3::Y), self.to_frame(DVec3::Z));
        // model = F^T frame (F is a signed permutation, orthogonal).
        f.transpose() * j * f
    }
}

/// (sin(th)/th, (1-cos(th))/th), with series near 0.
pub fn arc_ratios(th: f64, sn: f64, cs: f64) -> (f64, f64) {
    if th.abs() < 1e-3 {
        let t2 = th * th;
        (1.0 - t2 / 6.0, th * 0.5 * (1.0 - t2 / 12.0))
    } else {
        (sn / th, (1.0 - cs) / th)
    }
}

/// det(M) * M^-T: columns m1 x m2, m2 x m0, m0 x m1.
pub fn cofactor(m: &DMat3) -> DMat3 {
    DMat3::from_cols(m.y_axis.cross(m.z_axis), m.z_axis.cross(m.x_axis), m.x_axis.cross(m.y_axis))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::Axis;

    fn lcg(seed: &mut u64) -> f64 {
        *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((*seed >> 11) as f64) / ((1u64 << 53) as f64)
    }

    fn rnd(seed: &mut u64) -> DVec3 {
        DVec3::new(lcg(seed) * 200.0 - 100.0, lcg(seed) * 200.0 - 100.0, lcg(seed) * 200.0 - 100.0)
    }

    fn bend90() -> DeformParams {
        DeformParams { axis: Axis::Y, bend_axis: Axis::X, lo: -50.0, hi: 50.0, bend: 90.0, ..Default::default() }
    }

    #[test]
    fn identity_changes_nothing() {
        let p = Prepared::new(&DeformParams::default());
        let mut s = 1;
        for _ in 0..100 {
            let v = rnd(&mut s);
            assert!((p.point(v) - v).length() < 1e-12);
        }
    }

    #[test]
    fn bend_keeps_the_neutral_line_length_and_turns_the_end_by_the_angle() {
        let p = Prepared::new(&bend90());
        // Neutral line runs along y at x = 0; arc length 100 over 90 degrees: radius 200/pi.
        let r = 100.0 / std::f64::consts::FRAC_PI_2;
        let end = p.point(DVec3::new(0.0, 50.0, 0.0));
        assert!((end - DVec3::new(r, -50.0 + r, 0.0)).length() < 1e-9, "{end}");
        // Beyond hi: straight carry-over along +x (the end tangent).
        let past = p.point(DVec3::new(0.0, 60.0, 0.0));
        assert!((past - end - DVec3::new(10.0, 0.0, 0.0)).length() < 1e-9, "{past}");
        // Before lo: untouched.
        assert_eq!(p.point(DVec3::new(3.0, -70.0, 4.0)), DVec3::new(3.0, -70.0, 4.0));
        // Negative bend side mirrors.
        let neg = Prepared::new(&DeformParams { bend_negative: true, ..bend90() });
        let e2 = neg.point(DVec3::new(0.0, 50.0, 0.0));
        assert!((e2 - DVec3::new(-r, -50.0 + r, 0.0)).length() < 1e-9);
    }

    #[test]
    fn jacobian_matches_central_differences() {
        let mut s = 7;
        for case in 0..6 {
            let params = DeformParams {
                axis: Axis::from_index(case % 3).unwrap(),
                bend_axis: Axis::from_index((case + 1 + case / 3) % 3).unwrap(),
                bend_negative: case % 2 == 1,
                center: rnd(&mut s) * 0.1,
                lo: -40.0,
                hi: 30.0,
                scale: DVec3::new(1.2, 0.8, 1.5),
                taper: 0.6,
                bend: 75.0 - 40.0 * case as f64,
                twist: 200.0 - 90.0 * case as f64,
                twist_pivot: rnd(&mut s) * 0.2,
                ..Default::default()
            }
            .clamped();
            let p = Prepared::new(&params);
            for _ in 0..200 {
                let v = rnd(&mut s);
                let j = p.jacobian(v);
                let h = 1e-5;
                for axis in 0..3 {
                    let mut d = DVec3::ZERO;
                    d[axis] = h;
                    let num = (p.point(v + d) - p.point(v - d)) / (2.0 * h);
                    let col = j.col(axis);
                    // Kinks at the limits: skip points within h of them.
                    let a = (v - params.center)[p.a] * p.scale.x;
                    if (a - p.lo).abs() < 1e-3 || (a - p.hi).abs() < 1e-3 {
                        continue;
                    }
                    assert!((num - col).length() < 1e-5 * (1.0 + col.length()), "case {case} {v} axis {axis}: {num} vs {col}");
                }
            }
        }
    }

    #[test]
    fn twist_turns_the_section_by_the_angle_with_rigid_carry_over() {
        // Axis y, frame (y, x, z) is left-handed: the twist must still be right-handed about +y.
        let p = Prepared::new(&DeformParams { axis: Axis::Y, bend_axis: Axis::X, lo: -50.0, hi: 50.0, twist: 90.0, ..Default::default() });
        assert!((p.point(DVec3::new(3.0, -60.0, 0.0)) - DVec3::new(3.0, -60.0, 0.0)).length() < 1e-12, "before lo: untouched");
        // At hi and beyond: +90 degrees about +y takes +z to +x and +x to -z.
        assert!((p.point(DVec3::new(0.0, 50.0, 2.0)) - DVec3::new(2.0, 50.0, 0.0)).length() < 1e-9);
        assert!((p.point(DVec3::new(2.0, 80.0, 0.0)) - DVec3::new(0.0, 80.0, -2.0)).length() < 1e-9);
        // Halfway: 45 degrees.
        let m = p.point(DVec3::new(0.0, 0.0, 2.0));
        let h = 2.0 * std::f64::consts::FRAC_1_SQRT_2;
        assert!((m - DVec3::new(h, 0.0, h)).length() < 1e-9, "{m}");
        // The bend side flag does not change the twist direction.
        let n = Prepared::new(&DeformParams { axis: Axis::Y, bend_axis: Axis::X, bend_negative: true, lo: -50.0, hi: 50.0, twist: 90.0, ..Default::default() });
        assert!((n.point(DVec3::new(0.0, 50.0, 2.0)) - DVec3::new(2.0, 50.0, 0.0)).length() < 1e-9);
        // A pivot off the center: the line through it does not move, points turn about it.
        let q = Prepared::new(&DeformParams { axis: Axis::Y, bend_axis: Axis::X, lo: -50.0, hi: 50.0, twist: 180.0, twist_pivot: DVec3::new(0.0, 0.0, 10.0), ..Default::default() });
        assert!((q.point(DVec3::new(0.0, 20.0, 10.0)) - DVec3::new(0.0, 20.0, 10.0)).length() < 1e-9);
        assert!((q.point(DVec3::new(0.0, 60.0, 12.0)) - DVec3::new(0.0, 60.0, 8.0)).length() < 1e-9);
        // About +z: +x goes to +y (right-handed frame).
        let z = Prepared::new(&DeformParams { axis: Axis::Z, bend_axis: Axis::X, lo: -50.0, hi: 50.0, twist: 90.0, ..Default::default() });
        assert!((z.point(DVec3::new(2.0, 0.0, 60.0)) - DVec3::new(0.0, 2.0, 60.0)).length() < 1e-9);
    }

    #[test]
    fn normals_stay_perpendicular_to_deformed_surfaces() {
        let p = Prepared::new(&DeformParams {
            taper: -0.5,
            twist: 120.0,
            twist_pivot: DVec3::new(3.0, 0.0, -7.0),
            scale: DVec3::new(2.0, 1.0, 0.5),
            ..bend90()
        });
        let mut s = 3;
        for _ in 0..500 {
            let v = rnd(&mut s);
            let t1 = rnd(&mut s).normalize();
            let t2 = rnd(&mut s).normalize();
            let n = t1.cross(t2).normalize();
            let (_, n2, _) = p.apply(v, n, t1);
            let j = p.jacobian(v);
            assert!(n2.dot(j * t1).abs() < 1e-9 * (j * t1).length().max(1.0));
            assert!(n2.dot(j * t2).abs() < 1e-9 * (j * t2).length().max(1.0));
            assert!(n2.dot(j * t1.cross(t2)) > 0.0, "normal keeps its side");
        }
    }
}
