//! Camera poses. The camera looks down its local +X, local +Y is its left and +Z its up (Source axes).
//! Angles follow the editor camera (`Camera3d`): yaw 0 looks down world +X and turns toward +Y, pitch is
//! positive looking up, roll turns the image about the view axis.

use glam::{DQuat, DVec3};

/// Pitch is kept inside this range so a look-at never passes the pole.
pub const MAX_PITCH: f64 = 89.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub pos: DVec3,
    pub rot: DQuat,
    /// Vertical field of view of the image area (inside any letterbox), degrees.
    pub fov: f64,
}

impl Pose {
    pub fn forward(&self) -> DVec3 {
        self.rot * DVec3::X
    }

    pub fn up(&self) -> DVec3 {
        self.rot * DVec3::Z
    }

    pub fn left(&self) -> DVec3 {
        self.rot * DVec3::Y
    }

    /// `[pitch, yaw, roll]` in degrees.
    pub fn angles(&self) -> [f64; 3] {
        to_pyr(self.rot)
    }
}

/// Rotation from pitch, yaw and roll (degrees).
pub fn from_pyr(pitch: f64, yaw: f64, roll: f64) -> DQuat {
    DQuat::from_rotation_z(yaw.to_radians())
        * DQuat::from_rotation_y(-pitch.to_radians())
        * DQuat::from_rotation_x(roll.to_radians())
}

/// `[pitch, yaw, roll]` (degrees) of a rotation.
pub fn to_pyr(q: DQuat) -> [f64; 3] {
    let f = (q * DVec3::X).normalize_or(DVec3::X);
    let yaw = if f.x.abs() < 1e-12 && f.y.abs() < 1e-12 { 0.0 } else { f.y.atan2(f.x).to_degrees() };
    let pitch = f.z.clamp(-1.0, 1.0).asin().to_degrees();
    let base = from_pyr(pitch, yaw, 0.0);
    let up = q * DVec3::Z;
    let roll = (-up.dot(base * DVec3::Y)).atan2(up.dot(base * DVec3::Z)).to_degrees();
    [pitch, yaw, roll]
}

/// Rotation looking along `dir` with a roll (degrees). Pitch is clamped to +-89 degrees.
pub fn look_rotation(dir: DVec3, roll: f64) -> DQuat {
    let d = dir.normalize_or(DVec3::X);
    let yaw = if d.x.abs() < 1e-9 && d.y.abs() < 1e-9 { 0.0 } else { d.y.atan2(d.x).to_degrees() };
    let pitch = d.z.clamp(-1.0, 1.0).asin().to_degrees().clamp(-MAX_PITCH, MAX_PITCH);
    from_pyr(pitch, yaw, roll)
}

/// Quaternion logarithm of a unit quaternion (a pure vector).
pub fn qlog(q: DQuat) -> DVec3 {
    let v = DVec3::new(q.x, q.y, q.z);
    let s = v.length();
    if s < 1e-12 {
        return DVec3::ZERO;
    }
    let angle = s.atan2(q.w);
    v * (angle / s)
}

/// Quaternion exponential of a pure vector.
pub fn qexp(v: DVec3) -> DQuat {
    let a = v.length();
    if a < 1e-12 {
        return DQuat::IDENTITY;
    }
    let s = a.sin() / a;
    DQuat::from_xyzw(v.x * s, v.y * s, v.z * s, a.cos()).normalize()
}

/// Slerp along the shortest arc.
pub fn slerp(a: DQuat, b: DQuat, t: f64) -> DQuat {
    let b = if a.dot(b) < 0.0 { -b } else { b };
    a.slerp(b, t).normalize()
}

/// Makes a sequence of quaternions continuous (each one on the same hemisphere as the one before), so
/// interpolation never takes the long way round (no flips).
pub fn make_continuous(qs: &mut [DQuat]) {
    for i in 1..qs.len() {
        if qs[i - 1].dot(qs[i]) < 0.0 {
            qs[i] = -qs[i];
        }
    }
}

/// Squad inner control point of `q[i]` from its neighbours (endpoints use themselves as neighbours).
pub fn squad_control(prev: DQuat, cur: DQuat, next: DQuat) -> DQuat {
    let inv = cur.inverse();
    let a = qlog(inv * next);
    let b = qlog(inv * prev);
    (cur * qexp(-(a + b) * 0.25)).normalize()
}

/// Spherical quadrangle interpolation between `q0` and `q1` with inner controls `s0`, `s1`.
pub fn squad(q0: DQuat, q1: DQuat, s0: DQuat, s1: DQuat, t: f64) -> DQuat {
    let a = slerp_raw(q0, q1, t);
    let b = slerp_raw(s0, s1, t);
    slerp_raw(a, b, 2.0 * t * (1.0 - t))
}

fn slerp_raw(a: DQuat, b: DQuat, t: f64) -> DQuat {
    let b = if a.dot(b) < 0.0 { -b } else { b };
    a.slerp(b, t).normalize()
}

/// Angle between two rotations in degrees.
pub fn angle_between(a: DQuat, b: DQuat) -> f64 {
    let d = a.dot(b).abs().clamp(0.0, 1.0);
    (2.0 * d.acos()).to_degrees()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pyr_round_trip_and_editor_convention() {
        for (p, y, r) in [(0.0, 0.0, 0.0), (30.0, 45.0, 0.0), (-20.0, -170.0, 12.0), (80.0, 90.0, -45.0)] {
            let q = from_pyr(p, y, r);
            let [p2, y2, r2] = to_pyr(q);
            assert!((p - p2).abs() < 1e-6 && (y - y2).abs() < 1e-6 && (r - r2).abs() < 1e-6, "{p} {y} {r}");
        }
        // Same forward as Camera3d::forward: (cp cy, cp sy, sp).
        let f = from_pyr(30.0, 60.0, 0.0) * DVec3::X;
        let (sp, cp) = 30f64.to_radians().sin_cos();
        let (sy, cy) = 60f64.to_radians().sin_cos();
        assert!((f - DVec3::new(cp * cy, cp * sy, sp)).length() < 1e-9);
    }

    #[test]
    fn log_exp_inverse() {
        let q = from_pyr(10.0, 120.0, 5.0);
        assert!(qexp(qlog(q)).dot(q).abs() > 1.0 - 1e-9);
    }

    #[test]
    fn look_rotation_clamps_the_pole() {
        let q = look_rotation(DVec3::Z, 0.0);
        assert!(to_pyr(q)[0] <= MAX_PITCH + 1e-9);
    }
}
