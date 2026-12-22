//! CSEET Cinematic Mode: editor-side state (the open project, the selected shot, the playhead, preview
//! playback, the render queue). The math lives in `hp_cine`; rendering and MCP live in the `hammerpro`
//! crate. Nothing here touches the map: shots are stored in a `*.cine.json` project file.

use std::path::PathBuf;

pub use hp_cine;
use hp_cine::{CineProject, Shot};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Playback {
    /// `frame.time` when playback started.
    pub started: f64,
    /// Playhead when playback started.
    pub from: f64,
    pub looping: bool,
}

#[derive(Debug, Default)]
pub struct CineRuntime {
    pub project: Option<CineProject>,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub selected: Option<String>,
    /// Seconds into the selected shot.
    pub playhead: f64,
    pub playing: Option<Playback>,
    /// Move the editor's 3D camera to the shot camera while scrubbing or playing.
    pub drive_camera: bool,
    /// Draw shot paths in the 2D and 3D views.
    pub layer: bool,
    pub show_panel: bool,
    pub queue: hp_cine::queue::RenderQueue,
    /// The capture policy (game look, no editor objects) is applied while a render job runs.
    pub capturing: bool,
    pub status: String,
    /// Selected keyframe index in the panel.
    pub selected_key: Option<usize>,
    /// `frame.time` when the current frame started waiting for assets.
    pub wait_since: Option<f64>,
    /// The Auto performance level and lock before capture started (captures hold the full plan).
    pub saved_perf: Option<(crate::runtime::PerfLevel, bool)>,
    /// What the last readiness check waited for (empty: ready).
    pub waiting_for: Vec<String>,
    /// The Cinematic workspace (stage 6) replaces the editor views while open; the layout is untouched.
    pub workspace: bool,
    /// Timeline view: visible range, snapping, loop, sequence mode.
    pub timeline: hp_cine::timeline::TimelineView,
    /// Selected keyframes of the selected shot (indices) and the focused track.
    pub selected_keys: Vec<usize>,
    pub track: Option<hp_cine::timeline::Track>,
    /// Selected music marker.
    pub selected_marker: Option<usize>,
    /// Cinematic undo (separate from the map's undo) and the project as of the last recorded step.
    pub history: hp_cine::timeline::History,
    pub baseline: Option<CineProject>,
    /// Label for the next recorded step (else "edit").
    pub edit_label: Option<String>,
    /// Workspace preview: with motion blur, at what size (long edge in pixels).
    pub preview_motion_blur: bool,
    pub preview_size: u32,
    /// Safe-frame guides (action 93%, title 90%) and the rule of thirds in the workspace viewport.
    pub guides: bool,
    /// The workspace path view: top (plan) or side (elevation).
    pub path_view_side: bool,
    /// Play the music during preview playback.
    pub music_on: bool,
    /// Selected take in the render queue panel.
    pub selected_take: Option<String>,
}

impl CineRuntime {
    /// Records an undo step when the project changed since the last one (call once per editor frame, and
    /// before undo/redo). `busy`: an edit is still in progress (a drag), so wait.
    pub fn commit_history(&mut self, busy: bool) -> bool {
        let Some(p) = self.project.as_ref() else {
            self.baseline = None;
            return false;
        };
        match &self.baseline {
            None => {
                self.baseline = Some(p.clone());
                false
            }
            Some(b) if b != p && !busy => {
                let label = self.edit_label.take().unwrap_or_else(|| "edit".to_owned());
                self.history.record(label, b);
                self.baseline = Some(p.clone());
                true
            }
            _ => false,
        }
    }

    /// A new project or a loaded one: the undo history starts again.
    pub fn reset_history(&mut self) {
        self.history.clear();
        self.baseline = self.project.clone();
        self.edit_label = None;
        self.selected_keys.clear();
    }

    pub fn undo(&mut self) -> Option<String> {
        self.commit_history(false);
        let p = self.project.as_mut()?;
        let l = self.history.undo(p)?;
        self.baseline = self.project.clone();
        self.dirty = true;
        self.fix_selection();
        Some(l)
    }

    pub fn redo(&mut self) -> Option<String> {
        self.commit_history(false);
        let p = self.project.as_mut()?;
        let l = self.history.redo(p)?;
        self.baseline = self.project.clone();
        self.dirty = true;
        self.fix_selection();
        Some(l)
    }

    /// Drops a selection that no longer exists (after undo, delete).
    pub fn fix_selection(&mut self) {
        let n = self.shot().map_or(0, |s| s.keyframes.len());
        if self.shot().is_none() {
            self.selected = self.project.as_ref().and_then(|p| p.shots.first()).map(|s| s.id.clone());
        }
        self.selected_keys.retain(|i| *i < n);
        if self.selected_key.is_some_and(|i| i >= n) {
            self.selected_key = None;
        }
    }

    /// Snaps a time with the timeline's snapping (frames at the project rate, music markers).
    pub fn snap(&self, t: f64) -> f64 {
        let fps = self.project.as_ref().map_or(24, |p| p.render.fps);
        let marks = self.project.as_ref().and_then(|p| p.music.as_ref()).map(|m| m.marker_times()).unwrap_or_default();
        let tv = &self.timeline;
        // Markers live on the sequence timeline: shift them into the selected shot's time.
        let start = self.shot_start();
        let local: Vec<f64> = marks.iter().map(|m| m - start).collect();
        hp_cine::timeline::snap_time(t, tv.snap, fps, &local, tv.snap_tolerance)
    }

    /// Sequence time where the selected shot starts.
    pub fn shot_start(&self) -> f64 {
        let (Some(p), Some(id)) = (self.project.as_ref(), self.selected.as_deref()) else { return 0.0 };
        hp_cine::timeline::sequence_starts(p).into_iter().find(|(s, _)| s == id).map_or(0.0, |(_, t)| t)
    }
}

impl CineRuntime {
    pub fn shot(&self) -> Option<&Shot> {
        let p = self.project.as_ref()?;
        let id = self.selected.as_deref()?;
        p.shot(id)
    }

    pub fn shot_mut(&mut self) -> Option<&mut Shot> {
        let id = self.selected.clone()?;
        self.project.as_mut()?.shot_mut(&id)
    }

    /// The selected shot's camera at the playhead.
    pub fn pose(&self) -> Option<hp_cine::Pose> {
        let s = self.shot()?;
        (!s.keyframes.is_empty()).then(|| s.sample(self.playhead))
    }

    /// Advances preview playback (wall time: preview only; renders use the cinematic clock).
    pub fn tick_playback(&mut self, now: f64) -> bool {
        let Some(p) = self.playing else { return false };
        let d = self.shot().map_or(0.0, Shot::duration);
        let mut t = p.from + (now - p.started).max(0.0);
        if t > d {
            if p.looping && d > 0.0 {
                t = t.rem_euclid(d);
            } else {
                t = d;
                self.playing = None;
            }
        }
        self.playhead = t;
        true
    }
}

thread_local! {
    static CLOCK: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
}

/// The cinematic clock while a cinematic frame is synced and rendered (seconds of the take), else None.
/// Animated models and light styles read it instead of wall time, so takes repeat exactly.
pub fn clock_override() -> Option<f64> {
    CLOCK.with(std::cell::Cell::get)
}

pub fn set_clock_override(t: Option<f64>) {
    CLOCK.with(|c| c.set(t.filter(|x| x.is_finite())));
}

/// Scene options while capturing: models and game sprites on, tool textures off, lighting preview when the
/// project renders lit (default).
pub fn capture_scene_options(state: &crate::AppState) -> crate::state::SceneOptions {
    crate::state::SceneOptions {
        show_models: true,
        show_helpers: true,
        show_tool_textures: false,
        lighting_preview: state.runtime.cine.project.as_ref().is_none_or(|p| p.render.lit),
        // Full-detail models: LOD switches keep the previous LOD near a threshold (history), and films want LOD 0.
        model_lods: false,
    }
}

/// Applies a shot pose to the editor's 3D camera (roll is not shown by the editor camera).
pub fn drive_camera(state: &mut crate::AppState, pose: &hp_cine::Pose) {
    let [pitch, yaw, _] = pose.angles();
    let c = &mut state.cameras.cam3d;
    c.pos = pose.pos;
    c.yaw_deg = yaw.rem_euclid(360.0);
    c.pitch_deg = pitch.clamp(-89.0, 89.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_stops_at_the_end_or_loops() {
        let mut rt = CineRuntime::default();
        let mut p = CineProject::default();
        let mut s = Shot::new("shot1", "a");
        s.keyframes = vec![
            hp_cine::Keyframe::default(),
            hp_cine::Keyframe { time: 2.0, position: glam::DVec3::X * 100.0, ..Default::default() },
        ];
        p.shots.push(s);
        rt.project = Some(p);
        rt.selected = Some("shot1".into());
        rt.playing = Some(Playback { started: 10.0, from: 0.0, looping: false });
        rt.tick_playback(11.0);
        assert_eq!(rt.playhead, 1.0);
        rt.tick_playback(15.0);
        assert_eq!(rt.playhead, 2.0);
        assert!(rt.playing.is_none());
        rt.playing = Some(Playback { started: 0.0, from: 0.0, looping: true });
        rt.tick_playback(3.0);
        assert_eq!(rt.playhead, 1.0);
        assert!(rt.pose().is_some_and(|p| (p.pos.x - 50.0).abs() < 1e-6));
    }
}
