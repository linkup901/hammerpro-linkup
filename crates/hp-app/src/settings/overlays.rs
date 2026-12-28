//! CSEET: switches for the viewport overlays that had no toggle of their own, plus the guided tour and
//! first-open hint state. See `crate::view_overlays` for the full "What's on screen" list.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlaySettings {
    /// Lines between path entities (path_track, path_corner, ...) drawn for every visible path, not only the
    /// selected one.
    pub path_lines: bool,
    /// The radius spheres of selected entities (light falloff, sound radius, fade distances).
    pub radius_spheres: bool,
    /// Target / parent / keyvalue helper lines of selected entities.
    pub helper_lines: bool,
    /// The problem-face highlight layer (nodraw slivers found by the live checks).
    pub problem_faces: bool,
    /// Distances, view cones and the test player of selected NPCs and ai_script_conditions.
    pub npc_ranges: bool,
    /// The actor of the selected scripted_sequence, posed at the script, and whether in the last frame of the action.
    pub script_ghost: bool,
    pub script_ghost_last: bool,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self { path_lines: true, radius_spheres: true, helper_lines: true, problem_faces: true, npc_ranges: true, script_ghost: true, script_ghost_last: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TourSettings {
    /// "Don't show again": the tour is no longer offered after the setup assistant.
    pub dont_offer: bool,
    /// The offer after the setup assistant was already shown once.
    pub offered: bool,
    /// Global "No hints": no first-open hint is shown.
    pub no_hints: bool,
    /// Overlay ids whose first-open hint was already shown.
    pub hints_seen: BTreeSet<String>,
    /// Track id -> index of the step to resume at.
    pub progress: BTreeMap<String, usize>,
    /// Tracks finished to the end.
    pub done: BTreeSet<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_files_load_and_round_trip() {
        let s: OverlaySettings = toml::from_str("path_lines = false\nunknown = 1\n").expect("parse");
        assert!(!s.path_lines && s.radius_spheres && s.helper_lines && s.problem_faces);
        let mut t = TourSettings::default();
        t.hints_seen.insert("connections".into());
        t.progress.insert("hammerpp".into(), 3);
        let back: TourSettings = toml::from_str(&toml::to_string(&t).expect("write")).expect("read");
        assert_eq!(back, t);
    }
}
