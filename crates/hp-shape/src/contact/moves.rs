//! The placement commands: each one answers the matrix that puts the object where the command
//! wants it. Nothing here changes the map, so every command can be previewed.

use glam::{DMat4, DQuat, DVec2, DVec3};

use super::scene::ContactScene;
use super::types::{ReceiverContact, ReceiverId, ReceiverKind};

/// Why a command has nothing to do or cannot do it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveIssue {
    /// No receiving surface within reach.
    NoSurface,
    /// It already touches.
    AlreadyTouching,
    /// It does not overlap anything.
    NothingOverlaps,
    /// No way out was found within the reach (the object is wedged between surfaces).
    Wedged,
    /// Fewer than three support points find a surface.
    TooFewSupports,
}

impl MoveIssue {
    pub fn message(self) -> &'static str {
        match self {
            MoveIssue::NoSurface => "no surface within reach",
            MoveIssue::AlreadyTouching => "it already touches",
            MoveIssue::NothingOverlaps => "it does not overlap anything",
            MoveIssue::Wedged => "no way out: it is wedged between surfaces",
            MoveIssue::TooFewSupports => "fewer than three support points have a surface under them",
        }
    }
}

pub type Moved = Result<DMat4, MoveIssue>;

fn shift(d: DVec3) -> DMat4 {
    DMat4::from_translation(d)
}

/// Turns about a point.
pub fn turn_about(pivot: DVec3, q: DQuat) -> DMat4 {
    shift(pivot) * DMat4::from_quat(q) * shift(-pivot)
}

/// A foot of the object in the start pose: the low points that can carry it.
#[derive(Clone, Debug, PartialEq)]
pub struct Foot {
    pub tips: Vec<DVec3>,
    /// -1 rear, +1 front, 0 no such split.
    pub front: i8,
    /// +1 left, -1 right, 0 no such split.
    pub left: i8,
}

impl Foot {
    /// A foot of one point (a custom contact point).
    pub fn point(p: DVec3) -> Self {
        Self { tips: vec![p], front: 0, left: 0 }
    }
}

/// One foot measured: its lowest point against the ground below it.
#[derive(Clone, Debug, PartialEq)]
pub struct SupportPoint {
    /// The foot in the start pose.
    pub start: DVec3,
    /// The foot at the probed place.
    pub point: DVec3,
    /// + gap, - depth along the down direction; `None` without a surface under it.
    pub distance: Option<f64>,
    pub surface: Option<DVec3>,
    /// Which way the surface looks there.
    pub normal: Option<DVec3>,
    pub receiver: Option<ReceiverId>,
    /// -1 rear, +1 front along the object's own forward axis, 0 when there is no such split.
    pub front: i8,
    /// +1 left, -1 right.
    pub left: i8,
}

impl SupportPoint {
    /// `front_left`, `rear_right`, ... or `point`.
    pub fn name(&self) -> &'static str {
        match (self.front, self.left) {
            (1, 1) => "front_left",
            (1, -1) => "front_right",
            (-1, 1) => "rear_left",
            (-1, -1) => "rear_right",
            (1, _) => "front",
            (-1, _) => "rear",
            (_, 1) => "left",
            (_, -1) => "right",
            _ => "point",
        }
    }
}

/// What an object stands on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rest {
    /// Receivers that carry it, the one with the largest contact first.
    pub on: Vec<usize>,
    /// Touching area on surfaces that look up, square units.
    pub area: f64,
    /// Its weight is over what it touches: it would not tip.
    pub stable: bool,
    /// Every foot is carried: the whole base stands on something.
    pub whole_base: bool,
    pub feet_carried: usize,
    pub feet: usize,
}

const LOOK_ABOVE: f64 = 16.0;
/// A foot this close to its surface is carried by it.
const CARRIED: f64 = 0.1;

impl ContactScene {
    /// Closes the gap to the nearest surface exactly, or moves out of the deepest overlap until
    /// it just touches. With `dir` the object goes that way instead of the shortest one.
    pub fn make_contact(&self, matrix: &DMat4, dir: Option<DVec3>, max: f64) -> Moved {
        let tol = self.levels().tolerance;
        if let Some(d) = dir.and_then(DVec3::try_normalize) {
            let over: Vec<ReceiverContact> = self
                .probe(matrix)
                .contacts
                .into_iter()
                .filter(|c| c.distance < -tol && c.normal.dot(d) < -0.2)
                .collect();
            let mut out = 0.0f64;
            for c in &over {
                out = out.max(self.exit_way(matrix, c.receiver, -d).ok_or(MoveIssue::Wedged)?);
            }
            if out > 0.0 {
                return Ok(shift(-d * out) * *matrix);
            }
            let hit = self.cast(matrix, d, max).ok_or(MoveIssue::NoSurface)?;
            if hit.t <= 1e-6 {
                return Err(MoveIssue::AlreadyTouching);
            }
            return Ok(shift(d * hit.t) * *matrix);
        }
        let c = *self.probe(matrix).nearest().ok_or(MoveIssue::NoSurface)?;
        if c.distance.abs() <= 1e-6 {
            return Err(MoveIssue::AlreadyTouching);
        }
        if c.distance < -tol {
            return self.remove_intersection(matrix, &[]);
        }
        Ok(shift(c.normal * -c.distance) * *matrix)
    }

    /// Moves the object outward by the shortest ways until it is clear of everything (just
    /// touching). The listed objects may stay overlapped.
    pub fn remove_intersection(&self, matrix: &DMat4, except: &[ReceiverId]) -> Moved {
        let tol = self.levels().tolerance;
        let worst = |m: &DMat4| {
            self.probe(m).contacts.into_iter().find(|c| c.distance < -tol.min(1e-3) && !except.contains(&c.id))
        };
        let Some(first) = worst(matrix) else { return Err(MoveIssue::NothingOverlaps) };
        let start = first.distance;
        let mut m = *matrix;
        let mut next = Some(first);
        let mut normals: Vec<DVec3> = Vec::new();
        for _ in 0..24 {
            let Some(c) = next else { return Ok(m) };
            // In a corner, the way out of one surface must not go back into the others.
            let mut way = c.normal * -c.distance;
            if let Some(prev) = normals.iter().rev().find(|p| p.dot(c.normal) < -1e-3 && p.dot(c.normal) > -0.98) {
                let along = (c.normal - *prev * c.normal.dot(*prev)).normalize_or(c.normal);
                way = along * (-c.distance / along.dot(c.normal).max(0.05));
            }
            normals.push(c.normal);
            m = shift(way) * m;
            next = worst(&m);
        }
        match next {
            None => Ok(m),
            Some(c) if c.distance > start * 0.02 && c.distance > -0.05 => Ok(m),
            Some(_) => Err(MoveIssue::Wedged),
        }
    }

    /// Puts the object at a signed distance from the surface it is nearest to: + keeps a gap,
    /// - embeds it that deep.
    pub fn set_distance(&self, matrix: &DMat4, dir: Option<DVec3>, distance: f64, max: f64) -> Moved {
        let touch = match self.make_contact(matrix, dir, max) {
            Ok(m) => m,
            Err(MoveIssue::AlreadyTouching) => *matrix,
            Err(e) => return Err(e),
        };
        let d = dir.and_then(DVec3::try_normalize);
        // The surface it was nearest to, not another one that meets it at the corner.
        let d = d.or_else(|| {
            let c = self.probe(matrix).nearest().copied()?;
            (c.distance > self.levels().tolerance).then_some(-c.normal)
        });
        let c = self
            .probe(&touch)
            .contacts
            .into_iter()
            .filter(|c| c.distance.abs() <= self.levels().tolerance * 2.0)
            .min_by(|a, b| {
                let k = |c: &ReceiverContact| d.map_or(0.0, |d| c.normal.dot(d));
                k(a).total_cmp(&k(b)).then(a.distance.abs().total_cmp(&b.distance.abs()))
            })
            .ok_or(MoveIssue::NoSurface)?;
        let n = d.filter(|d| c.normal.dot(-*d) < 0.999 && dir.is_none()).map_or(c.normal, |d| -d);
        let mut m = shift(n * distance) * touch;
        // On a corner the depth is not the way it went in: go on until it measures right.
        for _ in 0..24 {
            let Some(now) = self.probe_one(&m, c.receiver) else { break };
            let off = distance - now.distance;
            let gone = (m.w_axis - touch.w_axis).truncate().length();
            if off.abs() < 1e-7 || off.signum() != distance.signum() || gone > distance.abs() * 2.0 {
                break;
            }
            m = shift(n * off) * m;
        }
        Ok(m)
    }

    /// Turns the object so the side that faces the surface lies flat on it, keeping its turn
    /// around the surface normal, then puts it in contact. `sides`: the directions of the
    /// object that may lie on a surface (its axes, or its face normals), in the start pose.
    pub fn align_to_surface(&self, matrix: &DMat4, sides: &[DVec3], pivot: DVec3, dir: Option<DVec3>, max: f64) -> Moved {
        let c = match dir.and_then(DVec3::try_normalize) {
            Some(d) => {
                let hit = self.cast(matrix, d, max).ok_or(MoveIssue::NoSurface)?;
                hit.normal
            }
            None => self.probe(matrix).nearest().ok_or(MoveIssue::NoSurface)?.normal,
        };
        let turned = self.align_to_normal(matrix, sides, pivot, c);
        // Clear of the surface, then back onto it.
        let away = shift(c * 0.05) * turned;
        let clear = match self.remove_intersection(&away, &[]) {
            Ok(m) => m,
            Err(MoveIssue::NothingOverlaps) => away,
            Err(e) => return Err(e),
        };
        match self.cast(&clear, -c, max) {
            Some(h) => Ok(shift(-c * h.t) * clear),
            None => Ok(clear),
        }
    }

    /// Only the turn of [`ContactScene::align_to_surface`]: the side that looks most against
    /// `normal` is turned exactly against it, by the smallest rotation.
    pub fn align_to_normal(&self, matrix: &DMat4, sides: &[DVec3], pivot: DVec3, normal: DVec3) -> DMat4 {
        let rot = glam::DMat3::from_mat4(*matrix);
        let Some(side) = sides
            .iter()
            .filter_map(|s| (rot * *s).try_normalize())
            .min_by(|a, b| a.dot(normal).total_cmp(&b.dot(normal)))
        else {
            return *matrix;
        };
        turn_about(matrix.transform_point3(pivot), DQuat::from_rotation_arc(side, -normal)) * *matrix
    }

    /// How far the object must go along `dir` to be clear of one receiver it overlaps.
    pub fn exit_way(&self, matrix: &DMat4, receiver: usize, dir: DVec3) -> Option<f64> {
        self.exit_distance(matrix, receiver, dir.try_normalize()?)
    }

    /// Lowers the object until it first touches, or lifts it out of the ground it is sunk in.
    /// Things it overlaps sideways are left as they are.
    pub fn settle(&self, matrix: &DMat4, down: DVec3, max: f64) -> Moved {
        let d = down.try_normalize().unwrap_or(DVec3::NEG_Z);
        let m = self.lifted(matrix, d);
        match self.cast(&m, d, max) {
            // What the cast could not see (a face that looks inward) is still not left inside.
            Some(h) => Ok(self.lifted(&(shift(d * h.t) * m), d)),
            None if m != *matrix => Ok(m),
            None => Err(MoveIssue::NoSurface),
        }
    }

    /// Up out of what carries it, and out of a hair of overlap with anything else.
    fn lifted(&self, matrix: &DMat4, d: DVec3) -> DMat4 {
        /// Looked at this much lower: a part whose rim lies exactly in the surface cuts nothing.
        const NUDGE: f64 = 1e-3;
        let mut m = *matrix;
        for _ in 0..4 {
            let low = shift(d * NUDGE) * m;
            let mut lift = 0.0f64;
            for c in self.probe_near(&low, 1).contacts.iter().filter(|c| c.distance < 0.0) {
                let carries = c.normal.dot(d) < -0.5;
                if let Some(t) = self.exit_way(&low, c.receiver, -d).filter(|t| carries || *t <= 0.25) {
                    lift = lift.max(t - NUDGE);
                }
            }
            if lift <= 1e-7 {
                break;
            }
            m = shift(-d * lift) * m;
        }
        m
    }

    /// The feet of the object: separate low parts (legs, wheels), or the corners of a flat
    /// base. `down` is a direction of the start pose, `forward` the object's front.
    pub fn feet(&self, down: DVec3, forward: DVec3) -> Vec<Foot> {
        feet_of(self.moving().mesh(), down, forward)
    }

    /// The signed distance under every foot.
    pub fn supports(&self, matrix: &DMat4, feet: &[Foot], down: DVec3, max: f64) -> Vec<SupportPoint> {
        let d = down.try_normalize().unwrap_or(DVec3::NEG_Z);
        let b = self.moving().bounds();
        let above = LOOK_ABOVE.min((b.size().length() * 0.5).max(1.0));
        feet.iter()
            .filter_map(|foot| {
                foot.tips
                    .iter()
                    .map(|p| {
                        let w = matrix.transform_point3(*p);
                        let hit = self.ray_down(w - d * above, d, above + max);
                        SupportPoint {
                            start: *p,
                            point: w,
                            distance: hit.map(|h| h.0 - above),
                            surface: hit.map(|h| h.1),
                            normal: hit.map(|h| h.3),
                            receiver: hit.map(|h| h.2),
                            front: foot.front,
                            left: foot.left,
                        }
                    })
                    .min_by(|a, b| {
                        a.distance.unwrap_or(f64::MAX).total_cmp(&b.distance.unwrap_or(f64::MAX))
                    })
            })
            .collect()
    }

    fn ray_down(&self, from: DVec3, d: DVec3, max: f64) -> Option<(f64, DVec3, ReceiverId, DVec3)> {
        // The first surface that looks up: the inside of a table top above the foot does not count.
        let mut start = from;
        let mut gone = 0.0;
        for _ in 0..8 {
            let h = self.ray(start, d, max - gone)?;
            if h.normal.dot(d) < -0.05 {
                return Some((gone + h.distance, h.point, h.id, h.normal));
            }
            gone += h.distance + 1e-4;
            start = from + d * gone;
        }
        None
    }

    /// The best supporting orientation: tilts the object (at most `max_tilt` degrees) so three
    /// feet carry it with its weight between them and no foot is in the ground, like it would
    /// come to rest by itself.
    pub fn balance(&self, matrix: &DMat4, feet: &[Foot], down: DVec3, max: f64, max_tilt: f64) -> Moved {
        let d = down.try_normalize().unwrap_or(DVec3::NEG_Z);
        let base = self.settle(matrix, d, max)?;
        if feet.len() < 3 {
            return Err(MoveIssue::TooFewSupports);
        }
        let weight = self.moving().weight_point();
        let mut best: Option<(f64, DMat4)> = None;
        let n = feet.len();
        for i in 0..n {
            for j in i + 1..n {
                for k in j + 1..n {
                    let Some(m) = self.stand_on(&base, [&feet[i], &feet[j], &feet[k]], d, max) else { continue };
                    let tilt = tilt_degrees(&base, &m);
                    if tilt > max_tilt {
                        continue;
                    }
                    let s = self.supports(&m, feet, d, max);
                    let low = s.iter().filter_map(|p| p.distance).fold(f64::INFINITY, f64::min);
                    let high = s.iter().filter_map(|p| p.distance).fold(0.0, f64::max);
                    let frame = crate::sweep::Frame::new(d).unwrap_or(crate::sweep::Frame { e1: DVec3::X, e2: DVec3::Y, d });
                    let t = [&feet[i], &feet[j], &feet[k]].map(|f| frame.p2(m.transform_point3(f.tips[0])));
                    let carried = in_triangle(frame.p2(m.transform_point3(weight)), t, 0.05);
                    // Feet in the ground are worst, then a weight that would tip over.
                    let score = high + (-low - 0.005).max(0.0) * 1e3 + if carried { 0.0 } else { 1e2 } + tilt * 1e-3;
                    if best.as_ref().is_none_or(|b| score < b.0 - 1e-9) {
                        best = Some((score, m));
                    }
                }
            }
        }
        let (score, m) = best.ok_or(MoveIssue::TooFewSupports)?;
        if score > 1e3 {
            return Ok(base);
        }
        // The feet are points: let the real mesh touch.
        let done = self.settle(&m, d, max)?;
        let c = self.moving().bounds().center();
        let fell = (done.transform_point3(c) - base.transform_point3(c)).dot(d);
        // Turned into something and dropped through it: the level pose is the better one.
        if self.deepest(&done) > self.deepest(&base) + 0.02 || fell > self.moving().bounds().size().max_element() {
            return Ok(base);
        }
        Ok(done)
    }

    fn stand_on(&self, base: &DMat4, feet: [&Foot; 3], d: DVec3, max: f64) -> Option<DMat4> {
        let mut m = *base;
        for _ in 0..12 {
            let s = self.supports(&m, &feet.map(Clone::clone), d, max);
            if s.len() < 3 {
                return None;
            }
            let w = [s[0].point, s[1].point, s[2].point];
            let mut g = [DVec3::ZERO; 3];
            let mut worst = 0.0f64;
            for (i, x) in s.iter().enumerate() {
                let dist = x.distance?;
                worst = worst.max(dist.abs());
                g[i] = w[i] + d * dist;
            }
            if worst < 1e-5 {
                break;
            }
            let (a, b) = ((w[1] - w[0]).cross(w[2] - w[0]).try_normalize()?, (g[1] - g[0]).cross(g[2] - g[0]).try_normalize()?);
            if a.dot(b) < 0.2 {
                return None;
            }
            let (cw, cg) = ((w[0] + w[1] + w[2]) / 3.0, (g[0] + g[1] + g[2]) / 3.0);
            m = shift(d * (cg - cw).dot(d)) * turn_about(cw, DQuat::from_rotation_arc(a, b)) * m;
        }
        Some(m)
    }

    /// Lays the object on the ground's slope: its down side is turned to the plane that fits
    /// the ground under its feet best, keeping its turn, then it is settled.
    pub fn conform(&self, matrix: &DMat4, feet: &[Foot], down: DVec3, max: f64) -> Moved {
        let d = down.try_normalize().unwrap_or(DVec3::NEG_Z);
        let mut m = self.settle(matrix, d, max)?;
        let own = glam::DMat3::from_mat4(*matrix).inverse() * d;
        // Turned a little above the ground, so it comes down on it and not from inside.
        let lift = self.moving().bounds().size().max_element() * 0.5;
        for _ in 0..6 {
            let g: Vec<DVec3> = self.supports(&m, feet, d, max).iter().filter_map(|p| p.surface).collect();
            let n = fit_plane(&g, -d).ok_or(MoveIssue::TooFewSupports)?;
            let now = (glam::DMat3::from_mat4(m) * own).try_normalize().unwrap_or(d);
            let q = DQuat::from_rotation_arc(now, -n);
            if q.angle_between(DQuat::IDENTITY) < 1e-6 {
                break;
            }
            let pivot = m.transform_point3(self.moving().bounds().center());
            let next = self.settle(&(turn_about(pivot, q) * shift(-d * lift) * m), d, max + lift)?;
            if self.deepest(&next) > self.deepest(&m) + 0.02 {
                break;
            }
            m = next;
        }
        Ok(m)
    }

    /// What carries the object where it is, and whether it would stay there.
    pub fn rest(&self, matrix: &DMat4, feet: &[Foot], down: DVec3) -> Rest {
        let d = down.try_normalize().unwrap_or(DVec3::NEG_Z);
        let Some(f) = crate::sweep::Frame::new(d) else { return Rest::default() };
        let mut points: Vec<DVec2> = Vec::new();
        let mut on: Vec<(f64, usize)> = Vec::new();
        for c in self.probe_near(matrix, 4).contacts {
            if c.distance.abs() > CARRIED || c.normal.dot(d) > -0.5 {
                continue;
            }
            let a = self.contact_area(matrix, c.receiver);
            points.extend(a.polygons.iter().flatten().chain(&a.points).map(|p| f.p2(*p)));
            on.push((a.area, c.receiver));
        }
        let mut out = Rest { feet: feet.len(), ..Rest::default() };
        let mut worst = 0.0f64;
        for s in self.supports(matrix, feet, d, 1.0) {
            worst = worst.max(s.distance.map_or(f64::INFINITY, f64::abs));
            if s.distance.is_some_and(|x| x.abs() <= CARRIED) {
                out.feet_carried += 1;
                points.push(f.p2(s.point));
            }
        }
        on.sort_by(|a, b| b.0.total_cmp(&a.0));
        out.area = on.iter().map(|x| x.0).sum();
        out.on = on.into_iter().map(|x| x.1).collect();
        out.whole_base = out.feet > 0 && out.feet_carried == out.feet;
        let hull = crate::analyze::hull_2d(&points);
        let weight = f.p2(matrix.transform_point3(self.moving().weight_point()));
        // A thing made to stand on its base stands on it, however far a lamp's arm reaches.
        // Nor does a hair under one corner tip it.
        out.stable = out.whole_base
            || (out.feet >= 3 && !out.on.is_empty() && worst <= 0.3)
            || hull.len() >= 3
            && (0..hull.len()).all(|i| {
                let e = hull[(i + 1) % hull.len()] - hull[i];
                e.perp_dot(weight - hull[i]) >= -0.01 * e.length()
            });
        out
    }

    /// The nearest place beside the object, at most `reach` away along the ground, where its
    /// whole base stands level on one height with nothing in the way.
    pub fn flat_spot(&self, matrix: &DMat4, feet: &[Foot], down: DVec3, reach: f64) -> Option<DMat4> {
        let d = down.try_normalize().unwrap_or(DVec3::NEG_Z);
        let f = crate::sweep::Frame::new(d)?;
        if feet.len() < 3 {
            return None;
        }
        let level = |m: &DMat4| {
            let s = self.supports(m, feet, d, 8.0);
            let g: Vec<f64> = s.iter().filter_map(|p| p.distance).collect();
            let (lo, hi) = g.iter().fold((f64::MAX, f64::MIN), |a, x| (a.0.min(*x), a.1.max(*x)));
            g.len() == feet.len() && hi - lo < CARRIED * 0.5
        };
        let rings = (reach / 0.5).ceil().max(1.0) as usize;
        for r in 1..=rings {
            let r = reach * r as f64 / rings as f64;
            for k in 0..24 {
                let a = f64::from(k) * std::f64::consts::TAU / 24.0;
                let side = shift((f.e1 * a.cos() + f.e2 * a.sin()) * r) * *matrix;
                if !level(&side) {
                    continue;
                }
                let Ok(m) = self.settle(&side, d, 16.0) else { continue };
                if self.deepest(&m) <= self.levels().tolerance && self.rest(&m, feet, d).whole_base {
                    return Some(m);
                }
            }
        }
        None
    }

    /// The deepest overlap with anything, 0 when clear.
    pub fn deepest(&self, matrix: &DMat4) -> f64 {
        self.probe_near(matrix, 1).contacts.iter().map(|c| -c.distance).fold(0.0, f64::max)
    }

    /// The best seat on whatever is under the object: flat when that touches with every foot,
    /// otherwise the pose (settled, balanced or conformed) that leaves the smallest gap under
    /// the feet. The second value names the pose.
    pub fn best_seat(&self, matrix: &DMat4, feet: &[Foot], down: DVec3, max: f64, max_tilt: f64) -> Result<(DMat4, &'static str), MoveIssue> {
        let d = down.try_normalize().unwrap_or(DVec3::NEG_Z);
        let worst = |m: &DMat4| {
            let s = self.supports(m, feet, d, 64.0);
            let gaps = s.iter().filter_map(|p| p.distance).fold(0.0f64, |a, b| a.max(b.abs()));
            let hanging = s.iter().filter(|p| p.distance.is_none()).count();
            gaps + hanging as f64 * 64.0
        };
        let flat = self.settle(matrix, d, max)?;
        let mut best = (worst(&flat), flat, "settle");
        if best.0 <= self.levels().tolerance * 2.0 || feet.len() < 3 {
            return Ok((best.1, best.2));
        }
        // It leans as much as what carries it, not onto the things beside it.
        let slope = self
            .supports(&flat, feet, d, 8.0)
            .iter()
            .filter_map(|p| p.normal)
            .map(|n| n.dot(-d).clamp(-1.0, 1.0).acos().to_degrees())
            .fold(0.0, f64::max);
        let most = max_tilt.min(slope + 1.5);
        let inside = self.deepest(&flat);
        for (m, name) in [
            (self.balance(matrix, feet, d, max, most), "balance"),
            (self.conform(matrix, feet, d, max), "conform"),
        ] {
            let Ok(m) = m else { continue };
            let drop = (m.transform_point3(self.moving().bounds().center())
                - flat.transform_point3(self.moving().bounds().center()))
            .dot(d);
            // Not through the table to the floor, and not into a neighbour.
            if tilt_degrees(matrix, &m) > most || drop > 4.0 || self.deepest(&m) > inside + 0.02 {
                continue;
            }
            let w = worst(&m);
            if w < best.0 - 0.02 {
                best = (w, m, name);
            }
        }
        Ok((best.1, best.2))
    }

    /// Centres the object over a point of the surface, along the surface only.
    pub fn centre_on(&self, matrix: &DMat4, centre: DVec3, normal: DVec3) -> DMat4 {
        let n = normal.normalize_or(DVec3::Z);
        let e = crate::sweep::Frame::new(n).unwrap_or(crate::sweep::Frame { e1: DVec3::X, e2: DVec3::Y, d: DVec3::Z });
        let (mut lo, mut hi) = (DVec2::INFINITY, DVec2::NEG_INFINITY);
        for v in self.moving().mesh().used_vertices() {
            let p = e.p2(matrix.transform_point3(v));
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let d = e.p2(centre) - (lo + hi) * 0.5;
        shift(e.e1 * d.x + e.e2 * d.y) * *matrix
    }

    /// True when a receiver of this kind overlaps the object deeper than `depth`.
    pub fn overlaps_kind(&self, matrix: &DMat4, kind: ReceiverKind, depth: f64) -> bool {
        self.probe(matrix).contacts.iter().any(|c| c.kind == kind && c.distance < -depth)
    }
}

/// Angle between the up directions of two poses.
pub fn tilt_degrees(a: &DMat4, b: &DMat4) -> f64 {
    let r = glam::DMat3::from_mat4(*b) * glam::DMat3::from_mat4(*a).inverse();
    (r * DVec3::Z).normalize_or(DVec3::Z).z.clamp(-1.0, 1.0).acos().to_degrees()
}

fn in_triangle(p: DVec2, t: [DVec2; 3], slack: f64) -> bool {
    let s = (t[1] - t[0]).perp_dot(t[2] - t[0]).signum();
    (0..3).all(|k| {
        let e = t[(k + 1) % 3] - t[k];
        e.perp_dot(p - t[k]) * s >= -slack * e.length()
    })
}

/// Normal of the plane through points that lie side by side when seen along `up`.
fn fit_plane(points: &[DVec3], up: DVec3) -> Option<DVec3> {
    if points.len() < 3 {
        return None;
    }
    let f = crate::sweep::Frame::new(up)?;
    let c = points.iter().copied().sum::<DVec3>() / points.len() as f64;
    let (mut xx, mut xy, mut yy, mut xh, mut yh) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for p in points {
        let q = *p - c;
        let (e, h) = (f.p2(q), f.h(q));
        xx += e.x * e.x;
        xy += e.x * e.y;
        yy += e.y * e.y;
        xh += e.x * h;
        yh += e.y * h;
    }
    let det = xx * yy - xy * xy;
    if det < 1e-6 * (xx + yy).powi(2) {
        return None;
    }
    let (a, b) = ((xh * yy - yh * xy) / det, (yh * xx - xh * xy) / det);
    (f.d - f.e1 * a - f.e2 * b).try_normalize()
}

fn feet_of(mesh: &crate::TriMesh, down: DVec3, forward: DVec3) -> Vec<Foot> {
    let d = down.try_normalize().unwrap_or(DVec3::NEG_Z);
    let verts = mesh.used_vertices();
    if verts.is_empty() {
        return Vec::new();
    }
    let Some(f) = crate::sweep::Frame::new(d) else { return Vec::new() };
    let depth = |p: &DVec3| p.dot(d);
    let (lo, hi) = verts.iter().map(depth).fold((f64::MAX, f64::MIN), |a, h| (a.0.min(h), a.1.max(h)));
    let band = ((hi - lo) * 0.08).clamp(0.25, 6.0);
    let mut low: Vec<DVec3> = verts.into_iter().filter(|p| depth(p) >= hi - band).collect();
    low.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)).then(a.z.total_cmp(&b.z)));
    low.dedup_by(|a, b| a.distance_squared(*b) < 1e-4);
    let flat: Vec<DVec2> = low.iter().map(|p| f.p2(*p)).collect();
    let (mut a, mut b) = (DVec2::INFINITY, DVec2::NEG_INFINITY);
    for q in &flat {
        a = a.min(*q);
        b = b.max(*q);
    }
    let size = (b - a).max_element().max(1e-6);
    // Parts closer than this are one foot.
    let join = (size * 0.18).max(0.25);
    let mut group: Vec<usize> = (0..low.len()).collect();
    fn root(g: &mut [usize], mut i: usize) -> usize {
        while g[i] != i {
            g[i] = g[g[i]];
            i = g[i];
        }
        i
    }
    {
        // Points of one small cell are one foot; neighbouring cells join when two of their
        // points are close enough.
        let cell = join * 0.7;
        let mut cells: std::collections::BTreeMap<(i64, i64), Vec<usize>> = std::collections::BTreeMap::new();
        for (i, q) in flat.iter().enumerate() {
            cells.entry(((q.x / cell).floor() as i64, (q.y / cell).floor() as i64)).or_default().push(i);
        }
        for list in cells.values() {
            for w in list.windows(2) {
                let (x, y) = (root(&mut group, w[0]), root(&mut group, w[1]));
                group[x] = y;
            }
        }
        for (&(x, y), list) in &cells {
            for (dx, dy) in [(1, -1), (1, 0), (1, 1), (0, 1), (2, 0), (0, 2), (2, 1), (1, 2), (2, -1), (1, -2)] {
                let Some(other) = cells.get(&(x + dx, y + dy)) else { continue };
                if root(&mut group, list[0]) == root(&mut group, other[0]) {
                    continue;
                }
                let close = list.iter().take(64).any(|i| {
                    other.iter().take(64).any(|j| flat[*i].distance_squared(flat[*j]) < join * join)
                });
                if close {
                    let (a, b) = (root(&mut group, list[0]), root(&mut group, other[0]));
                    group[a] = b;
                }
            }
        }
        // A flat base has few corners far apart: triangles low down join them.
        let key = |p: DVec3| {
            let q = |v: f64| (v * 64.0).round() as i64;
            (q(p.x), q(p.y), q(p.z))
        };
        let index: std::collections::HashMap<(i64, i64, i64), usize> =
            low.iter().enumerate().map(|(i, p)| (key(*p), i)).collect();
        for t in 0..mesh.tris.len() {
            let tri = mesh.tri(t);
            if tri.iter().all(|p| depth(p) >= hi - band) {
                let k: Vec<usize> = tri.iter().filter_map(|p| index.get(&key(*p)).copied()).collect();
                for w in k.windows(2) {
                    let (x, y) = (root(&mut group, w[0]), root(&mut group, w[1]));
                    group[x] = y;
                }
            }
        }
    }
    let mut feet: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for i in 0..low.len() {
        let r = root(&mut group, i);
        feet.entry(r).or_default().push(i);
    }
    // The lowest board of a shelf hangs between its legs: not a foot.
    let deepest = |list: &[usize]| list.iter().map(|i| depth(&low[*i])).fold(f64::MIN, f64::max);
    feet.retain(|_, list| deepest(list) >= hi - 1.5);
    let mut out: Vec<Vec<DVec3>> = Vec::new();
    if feet.len() >= 3 && feet.len() <= 12 {
        for list in feet.values() {
            let deep = list.iter().map(|i| depth(&low[*i])).fold(f64::MIN, f64::max);
            let tips: Vec<usize> = list.iter().copied().filter(|i| depth(&low[*i]) >= deep - 0.05).collect();
            // The outline of the foot is enough.
            let hull = crate::analyze::hull_2d(&tips.iter().map(|i| flat[*i]).collect::<Vec<_>>());
            let mut at: Vec<DVec3> = tips
                .iter()
                .filter(|i| hull.iter().any(|h| h.distance_squared(flat[**i]) < 1e-6))
                .map(|i| low[*i])
                .collect();
            let step = at.len().div_ceil(12).max(1);
            at = at.into_iter().step_by(step).collect();
            out.push(at);
        }
    } else {
        // One base (or two rails): its four outermost corners in the object's own frame.
        let fw = f.p2(forward).try_normalize().unwrap_or(DVec2::X);
        let deep = low.iter().map(depth).fold(f64::MIN, f64::max);
        let tight: Vec<usize> = (0..low.len()).filter(|i| depth(&low[*i]) >= deep - 0.05).collect();
        let near: Vec<usize> = (0..low.len()).filter(|i| depth(&low[*i]) >= deep - band.min(0.25)).collect();
        let pick = if tight.len() >= 3 { tight } else if near.len() >= 3 { near } else { (0..low.len()).collect() };
        for s in [fw + fw.perp(), fw - fw.perp(), -fw + fw.perp(), -fw - fw.perp()] {
            let i = pick.iter().copied().max_by(|x, y| flat[*x].dot(s).total_cmp(&flat[*y].dot(s)));
            if let Some(i) = i
                && !out.iter().any(|p| p[0].distance_squared(low[i]) < 1e-4)
            {
                out.push(vec![low[i]]);
            }
        }
    }
    let fw = (forward - d * forward.dot(d)).normalize_or(f.e1);
    let left = (-d).cross(fw);
    let centre = |t: &[DVec3]| t.iter().copied().sum::<DVec3>() / t.len().max(1) as f64;
    out.retain(|t| !t.is_empty());
    let mid = out.iter().map(|t| centre(t)).sum::<DVec3>() / out.len().max(1) as f64;
    let span = |ax: DVec3| out.iter().map(|t| (centre(t) - mid).dot(ax).abs()).fold(0.0, f64::max);
    let (sf, sl) = (span(fw), span(left));
    let sign = |x: f64, s: f64| if s < 0.25 || x.abs() < s * 0.25 { 0 } else { x.signum() as i8 };
    let mut out: Vec<Foot> = out
        .into_iter()
        .map(|t| {
            let c = centre(&t) - mid;
            Foot { front: sign(c.dot(fw), sf), left: sign(c.dot(left), sl), tips: t }
        })
        .collect();
    out.sort_by(|x, y| y.front.cmp(&x.front).then(y.left.cmp(&x.left)));
    out
}
