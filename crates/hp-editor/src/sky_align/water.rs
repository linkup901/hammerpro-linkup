//! Rivers: where the map's water reaches the edge, and the water sheets of the sky room that carry it on.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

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
/// A river that ends sooner than this outside the map ends in plain view.
const SOON: f64 = 1024.0;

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
    /// The map's water ends this far inside the edge (0: it reaches it).
    pub short: f64,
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
    let mut wet: Vec<(usize, f64, f64)> = Vec::new();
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
                    wet.push((i, g.z, d));
                }
                break;
            }
            // Dry ground between the water and the edge: this is a bank, not a channel.
            d += 32.0;
        }
    }
    let mut out: Vec<Mouth> = Vec::new();
    let pts: Vec<DVec2> = wet.iter().map(|(i, _, _)| samples[*i].world_pos.truncate()).collect();
    for part in super::analyse::clusters(&pts, w.grid.cell * 1.6) {
        // One mouth per water height.
        let mut levels: Vec<(f64, Vec<usize>)> = Vec::new();
        for k in part {
            let (i, z, _) = wet[k];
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
            let short = wet.iter().filter(|x| list.contains(&x.0)).map(|x| x.2).fold(f64::INFINITY, f64::min);
            let visible = list.iter().any(|i| samples[*i].visible);
            out.push(Mouth { sheet, axis, sign: dir[axis].signum(), visible, short });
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

/// How a river goes on outside the map.
#[derive(Clone, Debug, Default)]
pub(super) struct Course {
    /// Sky ground that lies across the river, with the height of the water there. Empty: open.
    pub lip: Vec<DVec3>,
    /// The highest point in the way above the water.
    pub rise: f64,
    pub worst: DVec3,
    /// No way on at all: a hill closes the valley in plain view.
    pub closed: bool,
}

/// Follows the water out of the map from `m`, round its bends, to where it is [`SOON`] away. None: there is no sky
/// water right outside.
pub(super) fn course(w: &Work, m: &Mouth) -> Option<Course> {
    const CELL: f64 = 48.0;
    /// Crossing dry ground is worse than any way round.
    const DRY: u32 = 400;
    let (axis, k) = (m.axis, 1 - m.axis);
    let start = if m.sign > 0.0 { m.sheet.hi[axis] } else { m.sheet.lo[axis] };
    let org = {
        let mut q = (m.sheet.lo + m.sheet.hi) * 0.5;
        q[axis] = start + m.sign * CELL * 0.5;
        q
    };
    let at = |c: (i32, i32)| org + DVec2::new(f64::from(c.0), f64::from(c.1)) * CELL;
    // Height of the sky ground above the water of a cell.
    let look = |c: (i32, i32)| -> Option<(f64, f64)> {
        let q = at(c);
        let z = w.sky.water(q)?.z;
        let ground = w.sky.column(q).filter(|g| g.kind == Kind::Disp && g.z <= w.ceiling).map(|g| g.z);
        Some((z, ground.reduce(f64::max)? - z))
    };
    let mut cells: HashMap<(i32, i32), Option<(f64, f64)>> = HashMap::new();
    let mut best: HashMap<(i32, i32), (u32, (i32, i32))> = HashMap::new();
    let mut queue = BinaryHeap::new();
    let half = ((m.sheet.hi[k] - m.sheet.lo[k]) * 0.5 / CELL) as i32;
    for i in -half..=half {
        let c = if axis == 0 { (0, i) } else { (i, 0) };
        let Some((_, up)) = *cells.entry(c).or_insert_with(|| look(c)) else { continue };
        if up <= HILL {
            let cost = if up < 0.0 { 0 } else { DRY + up as u32 };
            best.insert(c, (cost, c));
            queue.push(Reverse((cost, c)));
        }
    }
    let any = cells.values().flatten().next().is_some();
    while let Some(Reverse((cost, c))) = queue.pop() {
        if best.get(&c).is_none_or(|b| b.0 < cost) {
            continue;
        }
        let wet = cells.get(&c).copied().flatten().is_some_and(|x| x.1 < 0.0);
        if wet && at(c).distance(org) >= SOON {
            let mut out = Course::default();
            let mut c = c;
            loop {
                if let Some((z, up)) = cells.get(&c).copied().flatten().filter(|x| x.1 >= 0.0) {
                    let p = at(c).extend(z);
                    out.lip.push(p);
                    if up >= out.rise {
                        out.rise = up;
                        out.worst = p;
                    }
                }
                let from = best[&c].1;
                if from == c {
                    return Some(out);
                }
                c = from;
            }
        }
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let n = (c.0 + dx, c.1 + dy);
            // Not back into the map, nor for miles.
            if n.0.abs().max(n.1.abs()) > 64 || w.world_ground(at(n)).is_some() {
                continue;
            }
            let Some((_, up)) = *cells.entry(n).or_insert_with(|| look(n)) else { continue };
            if up > HILL {
                continue;
            }
            let next = cost + 1 + if up < 0.0 { 0 } else { DRY + up as u32 };
            if best.get(&n).is_none_or(|b| next < b.0) {
                best.insert(n, (next, c));
                queue.push(Reverse((next, n)));
            }
        }
    }
    any.then(|| Course { closed: true, worst: org.extend(m.sheet.z), ..Course::default() })
}

/// Where the river is open across the near end of the strip it goes on in. None: a hill covers it.
pub(super) fn opening(w: &Work, s: &Sheet, axis: usize, sign: f64) -> Option<(f64, f64)> {
    let k = 1 - axis;
    let n = ((s.hi[k] - s.lo[k]) / 32.0).ceil().max(1.0) as usize;
    let step = (s.hi[k] - s.lo[k]) / n as f64;
    let mut out: Option<(f64, f64)> = None;
    for d in 0..8 {
        for c in 0..n {
            let mut q = DVec2::ZERO;
            q[axis] = if sign > 0.0 { s.lo[axis] } else { s.hi[axis] } + sign * (24.0 + 48.0 * f64::from(d));
            q[k] = s.lo[k] + (c as f64 + 0.5) * step;
            let mut ground = w.sky.column(q).filter(|g| g.kind == Kind::Disp && g.z <= w.ceiling).peekable();
            if ground.peek().is_some() && ground.all(|g| g.z < s.z) {
                let (a, b) = out.unwrap_or((q[k], q[k]));
                out = Some((a.min(q[k] - step * 0.5), b.max(q[k] + step * 0.5)));
            }
        }
    }
    out
}
