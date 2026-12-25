//! Sky ground in front of the map. The game draws the whole map over the sky room: where a player looks out over the
//! edge and sees another part of the map behind it, sky ground in between does not hide that part, it shows through.

use std::collections::VecDeque;

use glam::{DVec2, DVec3};
use rayon::prelude::*;

use super::field::Kind;
use super::work::Work;

/// Directions looked in from every place.
const DIRS: usize = 480;
/// Parts of the map further away than this are lost in fog or haze.
const FAR: f64 = 8192.0;
/// Places looked from.
const EYES: usize = 320;

/// A stretch without map in front of a visible part of it, along one direction.
#[derive(Clone, Copy, Debug)]
struct Run {
    from: f64,
    to: f64,
    /// Sky ground between has to stay below this line (rise over run from the eye).
    top: f64,
}

pub(super) struct Front {
    eyes: Vec<(DVec3, Vec<Vec<Run>>)>,
}

/// Sky ground in front of the map: where, how far over the line, and from which place.
pub(super) struct Hides {
    pub at: DVec3,
    pub by: f64,
    pub eye: usize,
}

impl Front {
    pub fn new(w: &Work, starts: &[DVec3], eye_height: f64) -> Front {
        let g = &w.grid;
        let cells = walkable(w, starts);
        let step = (cells.len() / EYES).max(1);
        let edge = |i: &usize| g.around(*i, 2).any(|(_, _, k)| g.outside[k]);
        let rim: Vec<usize> = cells.iter().copied().filter(edge).collect();
        let near = (rim.len() / (EYES / 2)).max(1);
        let mut list: Vec<usize> = cells.iter().copied().step_by(step).chain(rim.into_iter().step_by(near)).collect();
        list.sort_unstable();
        list.dedup();
        let eyes = list
            .par_iter()
            .map(|i| {
                let eye = g.center(*i).extend(g.ground[*i] + eye_height);
                let runs = (0..DIRS).map(|k| runs(w, eye, direction(k))).collect();
                (eye, runs)
            })
            .collect();
        Front { eyes }
    }

    /// The highest sky ground at `q` that hides nothing of the map from anywhere. Infinite: nothing is behind it.
    pub fn roof(&self, q: DVec2) -> f64 {
        let mut z = f64::INFINITY;
        for (eye, dirs) in &self.eyes {
            let v = q - eye.truncate();
            let d = v.length();
            if !(64.0..FAR).contains(&d) {
                continue;
            }
            let a = v.y.atan2(v.x).rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU * DIRS as f64;
            for k in [a.floor() as usize, a.ceil() as usize] {
                for r in &dirs[k % DIRS] {
                    if d > r.from && d < r.to {
                        z = z.min(eye.z + r.top * d);
                    }
                }
            }
        }
        z
    }

    /// Everything of the sky ground that stands over the line by more than `tol`.
    pub fn hides(&self, w: &Work, tol: f64) -> Vec<Hides> {
        self.eyes
            .par_iter()
            .enumerate()
            .flat_map_iter(|(i, (eye, dirs))| {
                let mut out = Vec::new();
                for (k, runs) in dirs.iter().enumerate() {
                    for r in runs {
                        let mut worst: Option<Hides> = None;
                        let mut d = r.from + 64.0;
                        while d < r.to - 64.0 {
                            let q = eye.truncate() + direction(k) * d;
                            if let Some(s) = w.sky_ground(q).filter(|s| s.kind == Kind::Disp) {
                                let by = s.z - (eye.z + r.top * d);
                                if by > tol && worst.as_ref().is_none_or(|x| by > x.by) {
                                    worst = Some(Hides { at: q.extend(s.z), by, eye: i });
                                }
                            }
                            d += 96.0;
                        }
                        out.extend(worst);
                    }
                }
                out
            })
            .collect()
    }
}

fn direction(k: usize) -> DVec2 {
    DVec2::from_angle(k as f64 / DIRS as f64 * std::f64::consts::TAU)
}

fn runs(w: &Work, eye: DVec3, dir: DVec2) -> Vec<Run> {
    let g = &w.grid;
    let step = g.cell * 0.5;
    let mut out: Vec<Run> = Vec::new();
    // The skyline of the map so far.
    let mut line = f64::NEG_INFINITY;
    let mut open: Option<f64> = None;
    // Stretches without map whose far side has shown nothing of the map yet.
    let mut waiting: Vec<(f64, f64)> = Vec::new();
    let mut last: Option<(f64, f64)> = None;
    let mut d = step;
    while d < FAR {
        let Some(i) = g.index(eye.truncate() + dir * d) else { break };
        if g.inside[i] {
            // The rim itself, not the middle of the cell behind it.
            let rim = || g.around(i, 1).filter(|(_, _, k)| g.inside[*k]).map(|(_, _, k)| g.ground[k]).fold(g.ground[i], f64::max);
            let first = open.is_some();
            if let Some(from) = open.take() {
                waiting.push((from, d));
            }
            let z = if first { rim() } else { g.ground[i] };
            let ground = (z - eye.z) / d;
            last = Some((d, z.max(rim())));
            let top = w.tops[i].map_or(ground, |t| (t - eye.z) / d);
            if top > line + 1e-6 && !waiting.is_empty() {
                // What shows of the map starts at its ground, or where the nearer map stops hiding it.
                let from = ground.max(line);
                out.extend(waiting.drain(..).map(|(a, b)| Run { from: a, to: b, top: from }));
            }
            line = line.max(ground);
        } else if g.outside[i] && open.is_none() {
            open = Some(d - step);
            if let Some((d, z)) = last.take() {
                line = line.max((z - eye.z) / d);
            }
        }
        d += step;
    }
    out.retain(|r| r.to - r.from > g.cell && r.top.is_finite());
    out
}

/// Cells a player can get to from the starts of the map on foot; everything that is not steep when there is no start.
fn walkable(w: &Work, starts: &[DVec3]) -> Vec<usize> {
    let g = &w.grid;
    let inside = || (0..g.inside.len()).filter(|i| g.inside[*i]);
    let mut seen = vec![false; g.inside.len()];
    let mut queue: VecDeque<usize> =
        starts.iter().filter_map(|p| g.index(p.truncate())).filter(|i| g.inside[*i]).collect();
    for i in &queue {
        seen[*i] = true;
    }
    while let Some(i) = queue.pop_front() {
        for (dx, dy, k) in g.around(i, 1) {
            // Up to 45 degrees; down any slope.
            let run = ((dx * dx + dy * dy) as f64).sqrt() * g.cell;
            if g.inside[k] && !seen[k] && g.ground[k] - g.ground[i] <= run {
                seen[k] = true;
                queue.push_back(k);
            }
        }
    }
    let reached: Vec<usize> = (0..seen.len()).filter(|i| seen[*i]).collect();
    if reached.len() * 20 >= inside().count() {
        return reached;
    }
    inside()
        .filter(|i| {
            g.around(*i, 1).all(|(_, _, k)| !g.inside[k] || (g.ground[k] - g.ground[*i]).abs() <= g.cell * 1.4)
        })
        .collect()
}
