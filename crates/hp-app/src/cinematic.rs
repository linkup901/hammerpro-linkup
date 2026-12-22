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
