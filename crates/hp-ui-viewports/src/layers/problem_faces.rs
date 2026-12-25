//! CSEET: faces of `nodraw_sliver` problems drawn with a highlight colour in the 3D views and the player view
//! (F6) while the problem exists, so the thin strip can be found at a glance. Visible slivers (warnings) are
//! bright; those no walkable spot can see (information) are drawn dimmer, in the editor 3D views only.

use hp_app::AppState;
use hp_app::view::ViewInfo;
use hp_editor::Severity;
use hp_render::Overlay;

use super::OverlayLayer;
use crate::overlay::{cross_marker, face_highlight};

pub(crate) fn layers() -> Vec<Box<dyn OverlayLayer>> {
    vec![Box::new(ProblemFaceLayer)]
}

pub const SLIVER_COLOR: [f32; 4] = [1.0, 0.15, 0.75, 1.0];
pub const SLIVER_UNSEEN_COLOR: [f32; 4] = [0.55, 0.55, 0.9, 1.0];
const MAX_FACES: usize = 512;

struct ProblemFaceLayer;

/// The faces to highlight and their colour; `player`: only the slivers a player can see.
pub fn sliver_faces(state: &AppState, player: bool) -> Vec<(hp_editor::FaceRef, [f32; 4])> {
    let rt = &state.runtime.health;
    let mut out = Vec::new();
    for p in rt.problems.iter().filter(|p| p.code == "nodraw_sliver" && !rt.is_ignored(p)) {
        let color = match p.severity {
            Severity::Info if player => continue,
            Severity::Info => SLIVER_UNSEEN_COLOR,
            _ => SLIVER_COLOR,
        };
        for f in &p.faces {
            if out.len() >= MAX_FACES {
                return out;
            }
            out.push((*f, color));
        }
    }
    out
}

impl OverlayLayer for ProblemFaceLayer {
    fn name(&self) -> &'static str {
        "problem_faces"
    }

    fn add(&self, state: &AppState, view: &ViewInfo, out: &mut Overlay) {
        // Clean perspective previews hide diagnostics, while the Problems
        // panel keeps the original findings and normal editing keeps its markers.
        let clean = !state.settings.view.show_helpers && !state.settings.helpers.show_editor_objects;
        if view.is_2d() || !state.settings.overlays.problem_faces || clean {
            return;
        }
        let player = state.runtime.lab.player.active;
        for (face, color) in sliver_faces(state, player) {
            if let Some(poly) = state.doc.face_polygon(face) {
                face_highlight(out, view, poly, color);
            }
        }
        // The whole face is outlined; a marker shows where its uncovered strip is.
        let rt = &state.runtime.health;
        for p in rt.problems.iter().filter(|p| p.code == "nodraw_sliver" && !rt.is_ignored(p)) {
            if player && p.severity == Severity::Info {
                continue;
            }
            if let Some((point, _)) = p.focus() {
                cross_marker(out, view, point, 10.0, [1.0, 1.0, 0.2, 1.0]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use hp_editor::{FaceRef, Problem, Severity};

    use super::*;

    #[test]
    fn slivers_are_listed_and_unseen_ones_hidden_in_the_player_view() {
        let mut state = hp_app::testing::test_state();
        assert!(sliver_faces(&state, false).is_empty());
        let mut warn = Problem::new(Severity::Warning, "nodraw_sliver", "x".into(), Vec::new(), false);
        warn.faces = vec![FaceRef { solid: 1, side: 0 }];
        let mut info = warn.clone();
        info.severity = Severity::Info;
        info.faces = vec![FaceRef { solid: 2, side: 3 }];
        state.runtime.health.problems = vec![warn, info];
        let all = sliver_faces(&state, false);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].1, SLIVER_COLOR);
        assert_eq!(all[1].1, SLIVER_UNSEEN_COLOR);
        assert_eq!(sliver_faces(&state, true).len(), 1);
    }
}
