//! The cinematic timeline (stage 6): tracks, keyframe edits in time (move, add, delete, snap), retiming shots,
//! fitting cuts to music markers, and the cinematic undo history (separate from the map's undo).
//!
//! Every edit is a plain function on a [`Shot`] or [`CineProject`] so it can be tested and driven over MCP the
//! same way the UI drives it. The UI pushes a project snapshot to [`History`] before each edit.

use serde::{Deserialize, Serialize};

use crate::path::{Keyframe, Shot};
use crate::project::CineProject;

/// Timeline tracks. Position keys every keyframe; the others show the keyframes that set that channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Track {
    Position,
    Rotation,
    Fov,
    Focus,
    Environment,
    Music,
}

impl Track {
    pub const ALL: [Track; 6] = [Track::Position, Track::Rotation, Track::Fov, Track::Focus, Track::Environment, Track::Music];

    pub fn id(self) -> &'static str {
        match self {
            Track::Position => "position",
            Track::Rotation => "rotation",
            Track::Fov => "fov",
            Track::Focus => "focus",
            Track::Environment => "environment",
            Track::Music => "music",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == s)
    }

    /// Whether keyframe `k` has a key on this track.
    pub fn keyed(self, k: &Keyframe) -> bool {
        match self {
            Track::Position => true,
            Track::Rotation => k.rotation.is_some() || k.look_at.is_some() || k.roll.is_some(),
            Track::Fov => k.fov.is_some(),
            Track::Focus => k.focus.is_some(),
            Track::Environment | Track::Music => false,
        }
    }
}

/// How times snap while editing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapMode {
    Off,
    /// Whole frames at the project frame rate.
    #[default]
    Frames,
    /// Music markers (within the tolerance), else whole frames.
    Markers,
}

impl SnapMode {
    pub const ALL: [SnapMode; 3] = [SnapMode::Off, SnapMode::Frames, SnapMode::Markers];

    pub fn id(self) -> &'static str {
        match self {
            SnapMode::Off => "off",
            SnapMode::Frames => "frames",
            SnapMode::Markers => "markers",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == s)
    }
}

/// The visible part of the timeline and its snapping.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimelineView {
    /// Seconds at the left and right edges.
    pub start: f64,
    pub end: f64,
    pub snap: SnapMode,
    /// Marker snap distance in seconds.
    pub snap_tolerance: f64,
    pub looping: bool,
    /// Show the whole sequence (every shot back to back) instead of the selected shot.
    pub sequence: bool,
}

impl Default for TimelineView {
    fn default() -> Self {
        Self { start: 0.0, end: 10.0, snap: SnapMode::Frames, snap_tolerance: 0.15, looping: false, sequence: false }
    }
}

/// Snaps `t` (seconds, never below 0): to the nearest marker within `tolerance` when `mode` is Markers, else to
/// whole frames (Frames and Markers), else unchanged.
pub fn snap_time(t: f64, mode: SnapMode, fps: u32, markers: &[f64], tolerance: f64) -> f64 {
    let t = if t.is_finite() { t.max(0.0) } else { 0.0 };
    if mode == SnapMode::Markers
        && let Some(m) = crate::music::snap(t, markers, tolerance)
    {
        return m.max(0.0);
    }
    if mode == SnapMode::Off {
        return t;
    }
    let f = f64::from(fps.max(1));
    (t * f).round() / f
}

/// Timecode `HH:MM:SS:FF` at `fps`.
pub fn timecode(t: f64, fps: u32) -> String {
    let fps = fps.max(1);
    let frames = (t.max(0.0) * f64::from(fps) + 1e-6).floor() as u64;
    let ff = frames % u64::from(fps);
    let s = frames / u64::from(fps);
    format!("{:02}:{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60, ff)
}

/// Moves keyframes `indices` of a shot by `dt` seconds, snapping each new time with `snap`. Keys never go below
/// 0 and never land on another key's time (they stop one frame short). Returns the moved keys' new indices
/// (the shot is re-sorted).
pub fn move_keys(shot: &mut Shot, indices: &[usize], dt: f64, snap: &dyn Fn(f64) -> f64, min_gap: f64) -> Vec<usize> {
    let n = shot.keyframes.len();
    let mut sel: Vec<usize> = indices.iter().copied().filter(|i| *i < n).collect();
    sel.sort_unstable();
    sel.dedup();
    if sel.is_empty() {
        return Vec::new();
    }
    // Tag keys so they can be found after sorting.
    let mut tagged: Vec<(bool, Keyframe)> = shot.keyframes.drain(..).enumerate().map(|(i, k)| (sel.binary_search(&i).is_ok(), k)).collect();
    let fixed: Vec<f64> = tagged.iter().filter(|(m, _)| !m).map(|(_, k)| k.time).collect();
    let mut placed: Vec<f64> = fixed.clone();
    for (moved, k) in tagged.iter_mut() {
        if !*moved {
            continue;
        }
        let mut t = snap((k.time + dt).max(0.0)).max(0.0);
        // Avoid stacking on another key.
        let mut guard = 0;
        while placed.iter().any(|p| (p - t).abs() < min_gap * 0.5) && guard < 1000 {
            t += if dt >= 0.0 { -min_gap } else { min_gap };
            if t < 0.0 {
                t = placed.iter().copied().fold(0.0, f64::max) + min_gap;
            }
            guard += 1;
        }
        k.time = t;
        placed.push(t);
    }
    tagged.sort_by(|a, b| a.1.time.total_cmp(&b.1.time));
    let out = tagged.iter().enumerate().filter(|(_, (m, _))| *m).map(|(i, _)| i).collect();
    shot.keyframes = tagged.into_iter().map(|(_, k)| k).collect();
    out
}

/// Adds a keyframe (an existing key at the same time is replaced). Returns its index.
pub fn add_key(shot: &mut Shot, key: Keyframe) -> usize {
    let t = key.time;
    if let Some(i) = shot.keyframes.iter().position(|k| (k.time - t).abs() < 1e-6) {
        shot.keyframes[i] = key;
        return i;
    }
    shot.keyframes.push(key);
    shot.sort();
    shot.keyframes.iter().position(|k| (k.time - t).abs() < 1e-9).unwrap_or(0)
}

/// Deletes keyframes; returns how many went.
pub fn delete_keys(shot: &mut Shot, indices: &[usize]) -> usize {
    let mut sel: Vec<usize> = indices.iter().copied().filter(|i| *i < shot.keyframes.len()).collect();
    sel.sort_unstable();
    sel.dedup();
    for i in sel.iter().rev() {
        shot.keyframes.remove(*i);
    }
    sel.len()
}

/// Clears one channel (track) of the given keys (Rotation clears rotation, look_at and roll).
pub fn clear_channel(shot: &mut Shot, indices: &[usize], track: Track) {
    for i in indices {
        if let Some(k) = shot.keyframes.get_mut(*i) {
            match track {
                Track::Rotation => {
                    k.rotation = None;
                    k.look_at = None;
                    k.roll = None;
                }
                Track::Fov => k.fov = None,
                Track::Focus => k.focus = None,
                _ => {}
            }
        }
    }
}

/// Scales every time in a shot (keyframes, look targets, environment keys) so it lasts `duration` seconds.
pub fn retime(shot: &mut Shot, duration: f64) -> bool {
    let d = shot.duration();
    if d <= 1e-9 || !duration.is_finite() || duration <= 0.0 {
        return false;
    }
    let s = duration / d;
    for k in &mut shot.keyframes {
        k.time *= s;
    }
    for l in &mut shot.look {
        l.time *= s;
        l.blend *= s;
    }
    for e in &mut shot.env.keys {
        e.time *= s;
    }
    true
}

/// Start time of each shot in sequence order (shots play back to back).
pub fn sequence_starts(p: &CineProject) -> Vec<(String, f64)> {
    let mut t = 0.0;
    p.ordered()
        .into_iter()
        .map(|s| {
            let start = t;
            t += s.duration();
            (s.id.clone(), start)
        })
        .collect()
}

/// Shot and local time at sequence time `t`.
pub fn locate(p: &CineProject, t: f64) -> Option<(String, f64)> {
    let ordered = p.ordered();
    let mut start = 0.0;
    for (i, s) in ordered.iter().enumerate() {
        let d = s.duration();
        if t < start + d || i + 1 == ordered.len() {
            return Some((s.id.clone(), (t - start).clamp(0.0, d)));
        }
        start += d;
    }
    None
}

/// Retimes the shots so every cut (the end of each shot in sequence order) lands on the nearest marker within
/// `tolerance` seconds. Returns the cuts that moved as (shot id, old end, new end) in sequence time.
pub fn fit_cuts_to_markers(p: &mut CineProject, markers: &[f64], tolerance: f64) -> Vec<(String, f64, f64)> {
    let ids: Vec<String> = p.ordered().iter().map(|s| s.id.clone()).collect();
    let mut start = 0.0;
    let mut moved = Vec::new();
    for id in ids {
        let Some(shot) = p.shot_mut(&id) else { continue };
        let d = shot.duration();
        let end = start + d;
        if let Some(m) = crate::music::snap(end, markers, tolerance)
            && m > start + 0.1
            && (m - end).abs() > 1e-9
            && retime(shot, m - start)
        {
            moved.push((id.clone(), end, m));
            start = m;
            continue;
        }
        start = end;
    }
    moved
}

/// The cinematic undo history: project snapshots with a label, separate from the map's undo.
#[derive(Debug, Default)]
pub struct History {
    undo: Vec<(String, CineProject)>,
    redo: Vec<(String, CineProject)>,
}

/// Steps kept.
pub const HISTORY_LIMIT: usize = 200;

impl History {
    /// Call with the project as it was before an edit.
    pub fn record(&mut self, label: impl Into<String>, before: &CineProject) {
        self.undo.push((label.into(), before.clone()));
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Restores the previous project; returns the undone edit's label.
    pub fn undo(&mut self, current: &mut CineProject) -> Option<String> {
        let (label, before) = self.undo.pop()?;
        let now = std::mem::replace(current, before);
        self.redo.push((label.clone(), now));
        Some(label)
    }

    pub fn redo(&mut self, current: &mut CineProject) -> Option<String> {
        let (label, after) = self.redo.pop()?;
        let now = std::mem::replace(current, after);
        self.undo.push((label.clone(), now));
        Some(label)
    }

    pub fn labels(&self) -> (Vec<String>, Vec<String>) {
        (self.undo.iter().map(|u| u.0.clone()).collect(), self.redo.iter().map(|u| u.0.clone()).collect())
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec3;

    fn kf(t: f64) -> Keyframe {
        Keyframe { time: t, position: DVec3::new(t * 100.0, 0.0, 0.0), ..Keyframe::default() }
    }

    fn shot() -> Shot {
        let mut s = Shot::new("shot1", "a");
        s.keyframes = vec![kf(0.0), kf(1.0), kf(2.0), kf(4.0)];
        s
    }

    #[test]
    fn move_add_delete_and_snap() {
        let mut s = shot();
        let frames = |t: f64| snap_time(t, SnapMode::Frames, 24, &[], 0.0);
        // Drag key 1 by 0.52 s: snaps to 1.5 (36 frames at 24 fps = 1.5 s).
        let new = move_keys(&mut s, &[1], 0.51, &frames, 1.0 / 24.0);
        assert_eq!(new, vec![1]);
        assert!((s.keyframes[1].time - 1.5).abs() < 1e-9, "{}", s.keyframes[1].time);
        // Drag it past key 2: the order follows time.
        let new = move_keys(&mut s, &[1], 1.0, &frames, 1.0 / 24.0);
        assert_eq!(new, vec![2]);
        assert_eq!(s.keyframes[2].position.x, 100.0);
        // Never onto another key's time.
        let new = move_keys(&mut s, &[2], 1.5, &frames, 1.0 / 24.0);
        assert!((s.keyframes[new[0]].time - 4.0).abs() > 1e-6);
        // Never below zero.
        let mut s = shot();
        move_keys(&mut s, &[3], -10.0, &|t| t, 0.01);
        assert!(s.keyframes.iter().all(|k| k.time >= 0.0));
        // Markers win over frames.
        let marks = [0.9];
        assert_eq!(snap_time(1.0, SnapMode::Markers, 24, &marks, 0.15), 0.9);
        assert!((snap_time(1.3, SnapMode::Markers, 24, &marks, 0.15) - 31.0 / 24.0).abs() < 1e-9);
        assert_eq!(snap_time(1.234, SnapMode::Off, 24, &marks, 0.15), 1.234);
        // Add replaces a key at the same time; delete removes.
        let mut s = shot();
        let i = add_key(&mut s, kf(3.0));
        assert_eq!((i, s.keyframes.len()), (3, 5));
        assert_eq!(add_key(&mut s, Keyframe { fov: Some(30.0), ..kf(3.0) }), 3);
        assert_eq!(s.keyframes.len(), 5);
        assert_eq!(delete_keys(&mut s, &[0, 3, 3, 99]), 2);
        assert_eq!(s.keyframes.len(), 3);
        assert_eq!(timecode(61.5, 24), "00:01:01:12");
        assert!(Track::Fov.keyed(&Keyframe { fov: Some(1.0), ..Keyframe::default() }));
        assert!(!Track::Focus.keyed(&Keyframe::default()));
    }

    #[test]
    fn retime_and_fit_cuts_to_markers() {
        let mut p = CineProject::default();
        let mut a = shot();
        a.id = "a".into();
        let mut b = shot();
        b.id = "b".into();
        p.shots = vec![a, b];
        assert_eq!(sequence_starts(&p), vec![("a".into(), 0.0), ("b".into(), 4.0)]);
        assert_eq!(locate(&p, 5.0), Some(("b".into(), 1.0)));
        let moved = fit_cuts_to_markers(&mut p, &[3.8, 8.5], 0.75);
        assert_eq!(moved.len(), 2);
        assert!((p.shots[0].duration() - 3.8).abs() < 1e-9);
        assert!((p.shots[1].duration() - 4.7).abs() < 1e-9);
        assert!((p.shots[0].keyframes[2].time - 1.9).abs() < 1e-9, "times scale with the shot");
    }

    #[test]
    fn undo_and_redo_are_separate_from_the_map() {
        let mut p = CineProject::default();
        let mut h = History::default();
        h.record("add shot", &p);
        p.shots.push(shot());
        h.record("move key", &p);
        let i = p.shots[0].keyframes.len() - 1;
        p.shots[0].keyframes[i].time = 9.0;
        assert_eq!(h.undo(&mut p).as_deref(), Some("move key"));
        assert_eq!(p.shots[0].keyframes[i].time, 4.0);
        assert_eq!(h.undo(&mut p).as_deref(), Some("add shot"));
        assert!(p.shots.is_empty());
        assert!(h.undo(&mut p).is_none());
        assert_eq!(h.redo(&mut p).as_deref(), Some("add shot"));
        assert_eq!(h.redo(&mut p).as_deref(), Some("move key"));
        assert_eq!(p.shots[0].keyframes[i].time, 9.0);
        // A new edit clears redo.
        h.undo(&mut p);
        h.record("other", &p);
        assert!(!h.can_redo());
    }
}
