//! CSEET Review and approvals: the ghost of the proposal selected in the Review panel, before (orange) and
//! after (green) its ticked changes.

use hp_app::AppState;
use hp_app::view::ViewInfo;
use hp_render::{Overlay, OverlayLine};

use super::OverlayLayer;

pub const BEFORE_COLOR: [f32; 4] = [1.0, 0.55, 0.15, 0.9];
pub const AFTER_COLOR: [f32; 4] = [0.3, 1.0, 0.45, 0.95];

pub(crate) fn layers() -> Vec<Box<dyn OverlayLayer>> {
    vec![Box::new(ReviewGhostLayer)]
}

pub struct ReviewGhostLayer;

impl OverlayLayer for ReviewGhostLayer {
    fn name(&self) -> &'static str {
        "review_ghost"
    }

    fn retained_version(&self, state: &AppState, _view: &ViewInfo) -> Option<u64> {
        let rt = &state.runtime.review;
        rt.selected.map(|_| rt.serial ^ state.sidecar.serial().rotate_left(32))
    }

    fn retained(&self, state: &AppState, _view: &ViewInfo, out: &mut Overlay) {
        let Some([before, after]) = hp_app::review::selected_ghost(state) else { return };
        let line = |[a, b]: &[glam::DVec3; 2], color| OverlayLine { a: a.as_vec3().to_array(), b: b.as_vec3().to_array(), color };
        out.lines_on_top.extend(before.iter().map(|s| line(s, BEFORE_COLOR)));
        out.lines_on_top.extend(after.iter().map(|s| line(s, AFTER_COLOR)));
    }
}

#[cfg(test)]
mod tests {
    use egui::{Rect, pos2, vec2};
    use glam::{DVec2, DVec3};
    use hp_app::automation::{self as auto, Scope};
    use hp_app::view::{Camera2d, Camera3d, ViewKind};
    use hp_editor::{ObjRef, Owner};

    use super::*;

    #[test]
    fn the_ghost_shows_the_selected_proposal() {
        let mut state = hp_app::testing::test_state();
        let view = ViewInfo {
            index: 0,
            kind: ViewKind::Perspective,
            rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0)),
            cam3d: Camera3d::default(),
            cam2d: Camera2d { center: DVec2::ZERO, zoom: 1.0 },
            pixels_per_point: 1.0,
            grid: 16.0,
        };
        let layer = ReviewGhostLayer;
        assert_eq!(layer.retained_version(&state, &view), None);
        let bounds = hp_geom::Aabb::new(DVec3::ZERO, DVec3::splat(64.0));
        let a = state.doc.create_primitive(&hp_geom::PrimitiveParams { bounds, ..Default::default() }, Owner::World).unwrap()[0];
        auto::edit(&mut state, Scope::Global, |l| auto::set(l, auto::STAGE_FOR_REVIEW, "enabled", "on")).unwrap();
        let (_, id) = hp_app::review::run_fix(&mut state, hp_app::review::Source::Mcp, "t", "", |s| s.doc.translate(&[ObjRef::Solid(a)], DVec3::Z * 32.0));
        hp_app::review::preview(&mut state, id.unwrap()).unwrap();
        assert!(layer.retained_version(&state, &view).is_some());
        let mut out = Overlay::default();
        layer.retained(&state, &view, &mut out);
        assert!(out.lines_on_top.iter().any(|l| l.color == BEFORE_COLOR));
        assert!(out.lines_on_top.iter().any(|l| l.color == AFTER_COLOR));
    }
}