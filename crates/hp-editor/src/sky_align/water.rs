//! Rivers: where the map's water reaches the edge, and the water sheets of the sky room that carry it on.

use glam::{DVec2, DVec3};

use super::field::Kind;
use super::scene::{Mat, SkyScene};
use super::work::Work;
use super::{EdgeSample, EdgeStatus};

/// The map's water may stop this far inside the edge and still be meant to go on.
const INWARD: f64 = 512.0;
/// Two sheets this close are one.
pub(super) const TOUCH: f64 = 8.0;
/// Longest gap in a river that is still a gap (and not two rivers).
const LONGEST: f64 = 2048.0;

/// Ground this much above the water is a hill the river ends behind, not something lying in it.
pub(super) const HILL: f64 = 160.0;
/// ... and so is ground that covers it for longer than this.
const LONG_LIP: f64 = 1024.0;

/// A rectangle in the world, seen from above.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sheet {
    pub lo: DVec2,
    pub hi: DVec2,
    pub z: f64,
}

/// One water brush of the sky room (index into the brushes of the scene).
#[derive(Clone, Copy, Debug)]
pub(super) struct Strip {
    pub brush: usize,
    pub sheet: Sheet,
}

/// A stretch of the map's edge where its water leaves.
#[derive(Clone, Debug)]
pub(super) struct Mouth {
    pub sheet: Sheet,
    /// 0 = x, 1 = y; and the sign of the way out.
    pub axis: usize,
    pub sign: f64,
    pub visible: bool,
}

/// A piece of water that is missing between two sheets.
#[derive(Clone, Copy, Debug)]
pub(super) struct Missing {
    pub from: Sheet,
    pub to: Sheet,
    pub axis: usize,
    pub sign: f64,
    pub length: f64,
}

pub(super) fn strips(scene: &SkyScene) -> Vec<Strip> {
    let mut out = Vec::new();
    for (i, b) in scene.sky.brushes.iter().enumerate() {
        for (f, m) in b.geom.faces.iter().zip(&b.mats) {
            if *m != Mat::Water || f.plane.normal.z < 0.9 {
                continue;
            }
            let pts: Vec<DVec3> = f.vertices.iter().map(|p| scene.space.to_world(*p)).collect();
            let lo = pts.iter().copied().fold(DVec3::INFINITY, DVec3::min);
            let hi = pts.iter().copied().fold(DVec3::NEG_INFINITY, DVec3::max);
            out.push(Strip { brush: i, sheet: Sheet { lo: lo.truncate(), hi: hi.truncate(), z: hi.z } });
        }
    }
    out
}

/// How much of the narrower of two sheets lies beside the other, across `axis`.
fn beside(a: &Sheet, b: &Sheet, axis: usize) -> f64 {
    let k = 1 - axis;
    let over = a.hi[k].min(b.hi[k]) - a.lo[k].max(b.lo[k]);
    over / (a.hi[k] - a.lo[k]).min(b.hi[k] - b.lo[k]).max(1.0)
}

/// How far `b` starts beyond the end of `a` along `axis` (negative: they overlap).
fn ahead(a: &Sheet, b: &Sheet, axis: usize, sign: f64) -> f64 {
    if sign > 0.0 { b.lo[axis] - a.hi[axis] } else { a.lo[axis] - b.hi[axis] }
}

fn touching(a: &Sheet, b: &Sheet) -> bool {
    a.lo.x <= b.hi.x + TOUCH && b.lo.x <= a.hi.x + TOUCH && a.lo.y <= b.hi.y + TOUCH && b.lo.y <= a.hi.y + TOUCH
}

/// The river each strip belongs to.
pub(super) fn rivers(strips: &[Strip]) -> Vec<usize> {
    let mut of: Vec<usize> = (0..strips.len()).collect();
    loop {
        let mut changed = false;
        for i in 0..strips.len() {
            for j in 0..i {
                if of[i] != of[j]
                    && (strips[i].sheet.z - strips[j].sheet.z).abs() < 16.0
                    && touching(&strips[i].sheet, &strips[j].sheet)
                {
                    let m = of[i].min(of[j]);
                    (of[i], of[j]) = (m, m);
                    changed = true;
                }
            }
        }
        if !changed {
            return of;
        }
    }
}

/// Where the map's water leaves over the edge.
pub(super) fn mouths(w: &Work, samples: &[EdgeSample]) -> Vec<Mouth> {
    let mut wet: Vec<(usize, f64)> = Vec::new();
    for (i, s) in samples.iter().enumerate() {
        if s.status == EdgeStatus::Closed {
            continue;
        }
        let (e, out) = (s.world_pos.truncate(), s.outward.truncate());
        let mut d = 0.0;
        while d <= INWARD {
            let q = e - out * d;
            if let Some(g) = w.world.water(q) {
                let bed = w.world_ground(e).map_or(f64::NEG_INFINITY, |x| x.z);
                if d == 0.0 || bed < g.z - 1.0 {
                    wet.push((i, g.z));
                }
                break;
            }
            // Dry ground between the water and the edge: this is a bank, not a channel.
            d += 32.0;
        }
    }
    let mut out: Vec<Mouth> = Vec::new();
    let pts: Vec<DVec2> = wet.iter().map(|(i, _)| samples[*i].world_pos.truncate()).collect();
    for part in super::analyse::clusters(&pts, w.grid.cell * 1.6) {
        // One mouth per water height.
        let mut levels: Vec<(f64, Vec<usize>)> = Vec::new();
        for k in part {
            let (i, z) = wet[k];
            match levels.iter_mut().find(|l| (l.0 - z).abs() < 4.0) {
                Some(l) => l.1.push(i),
                None => levels.push((z, vec![i])),
            }
        }
        for (z, list) in levels {
            let dir: DVec2 = list.iter().map(|i| samples[*i].outward.truncate()).sum();
            let axis = usize::from(dir.y.abs() > dir.x.abs());
            let mut sheet = Sheet { lo: DVec2::INFINITY, hi: DVec2::NEG_INFINITY, z };
            for i in &list {
                let p = samples[*i].world_pos.truncate();
                sheet.lo = sheet.lo.min(p);
                sheet.hi = sheet.hi.max(p);
            }
            let k = 1 - axis;
            sheet.lo[k] -= w.grid.cell * 0.5;
            sheet.hi[k] += w.grid.cell * 0.5;
            let visible = list.iter().any(|i| samples[*i].visible);
            out.push(Mouth { sheet, axis, sign: dir[axis].signum(), visible });
        }
    }
    out
}

/// The strip that carries the water of `m` on, and the length of the gap before it.
pub(super) fn next_strip(m: &Mouth, strips: &[Strip]) -> Option<(usize, f64)> {
    strips
        .iter()
        .enumerate()
        .filter(|(_, s)| beside(&m.sheet, &s.sheet, m.axis) > 0.25)
        .map(|(i, s)| (i, ahead(&m.sheet, &s.sheet, m.axis, m.sign)))
        .filter(|(i, d)| {
            // It has to end beyond the mouth, too.
            let s = &strips[*i].sheet;
            let past = if m.sign > 0.0 { s.hi[m.axis] - m.sheet.hi[m.axis] } else { m.sheet.lo[m.axis] - s.lo[m.axis] };
            *d <= LONGEST && past > 64.0
        })
        .map(|(i, d)| (i, d.max(0.0)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Gaps inside the rivers of the sky room, outside the map.
pub(super) fn gaps(w: &Work, strips: &[Strip]) -> Vec<Missing> {
    let mut out = Vec::new();
    for (i, a) in strips.iter().enumerate() {
        for axis in 0..2 {
            let mut best: Option<(f64, usize)> = None;
            for (j, b) in strips.iter().enumerate() {
                if i == j || (a.sheet.z - b.sheet.z).abs() > 16.0 || beside(&a.sheet, &b.sheet, axis) <= 0.25 {
                    continue;
                }
                let d = ahead(&a.sheet, &b.sheet, axis, 1.0);
                if d > -64.0 && best.is_none_or(|x| d < x.0) {
                    best = Some((d, j));
                }
            }
            let Some((d, j)) = best.filter(|b| b.0 > 64.0 && b.0 <= LONGEST) else { continue };
            // A sheet that begins inside another one's length is not the next piece of a river.
            let b = &strips[j].sheet;
            let mid = (a.sheet.lo.max(b.lo) + a.sheet.hi.min(b.hi)) * 0.5;
            if w.grid.is_inside(mid) || under_a_hill(w, &a.sheet, b, axis, mid) {
                continue;
            }
            out.push(Missing { from: a.sheet, to: *b, axis, sign: 1.0, length: d });
        }
    }
    out
}

/// Does the river end behind a hill between the two sheets? Then nothing is missing.
fn under_a_hill(w: &Work, a: &Sheet, b: &Sheet, axis: usize, mid: DVec2) -> bool {
    (0..=16).any(|k| {
        let mut q = mid;
        q[axis] = a.hi[axis] + (b.lo[axis] - a.hi[axis]) * f64::from(k) / 16.0;
        w.sky_ground(q).is_some_and(|g| g.kind == Kind::Disp && g.z > a.z + HILL)
    })
}

/// Sky ground that lies across the water of a river.
#[derive(Clone, Debug, Default)]
pub(super) struct Lips {
    /// Points of it, with the height of the water there.
    pub points: Vec<DVec3>,
    /// Highest point above the water.
    pub rise: f64,
    pub worst: DVec3,
}

/// Follows the river out of the map from `m`: ground that comes out of the water in the middle of it and goes under
/// again. Where a hill closes the valley the river ends.
pub(super) fn lips(w: &Work, m: &Mouth) -> Lips {
    let mut out = Lips::default();
    let k = 1 - m.axis;
    let wide = m.sheet.hi[k] - m.sheet.lo[k];
    let start = if m.sign > 0.0 { m.sheet.hi[m.axis] } else { m.sheet.lo[m.axis] };
    for c in 0..9 {
        let mut q = DVec2::ZERO;
        q[k] = m.sheet.lo[k] + wide * (0.2 + 0.6 * f64::from(c) / 8.0);
        let mut dry: Vec<(DVec3, f64)> = Vec::new();
        let mut d = 8.0;
        while d < 16384.0 {
            q[m.axis] = start + m.sign * d;
            d += 32.0;
            if w.world_ground(q).is_some() {
                continue;
            }
            let water = w.sky.water(q).map(|g| g.z);
            let ground = w
                .sky
                .column(q)
                .filter(|g| g.kind == Kind::Disp && g.z <= w.ceiling)
                .map(|g| g.z)
                .reduce(f64::max);
            let Some(ground) = ground else { break };
            let z = water.unwrap_or(m.sheet.z);
            if ground >= z {
                dry.push((q.extend(z), ground - z));
                if ground - z > HILL || dry.len() as f64 * 32.0 > LONG_LIP {
                    break;
                }
            } else if water.is_some() {
                for (p, up) in dry.drain(..) {
                    out.points.push(p);
                    if up >= out.rise {
                        out.rise = up;
                        out.worst = p;
                    }
                }
            }
        }
    }
    out
}
