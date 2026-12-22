//! CSEET Cinematic Mode layer: shot paths, keyframes and the shot camera at the playhead, in the 2D and 3D
//! views, while the cinematic layer is on. Never drawn in cinematic renders (they use no editor overlay).

use glam::DVec3;
use hp_app::AppState;
use hp_app::view::ViewInfo;
use hp_render::{Overlay, OverlayLine};

use super::OverlayLayer;

pub(crate) fn layers() -> Vec<Box<dyn OverlayLayer>> {
    vec![Box::new(CinematicLayer)]
}

pub const PATH_COLOR: [f32; 4] = [0.45, 0.65, 0.95, 1.0];
pub const SELECTED_COLOR: [f32; 4] = [1.0, 0.72, 0.2, 1.0];
pub const CAMERA_COLOR: [f32; 4] = [1.0, 0.3, 0.3, 1.0];
const SAMPLES: usize = 96;

struct CinematicLayer;

fn line(out: &mut Overlay, a: DVec3, b: DVec3, color: [f32; 4]) {
    out.lines_on_top.push(OverlayLine { a: a.as_vec3().to_array(), b: b.as_vec3().to_array(), color });
}

/// The lines of the layer (shared with tests).
pub fn cinematic_lines(state: &AppState, out: &mut Overlay) {
    let rt = &state.runtime.cine;
    let Some(p) = rt.project.as_ref().filter(|_| rt.layer) else { return };
    for s in &p.shots {
        if s.keyframes.is_empty() {
            continue;
        }
        let sel = rt.selected.as_deref() == Some(s.id.as_str());
        let color = if sel { SELECTED_COLOR } else { PATH_COLOR };
        let pts = s.path_points(SAMPLES);
        for w in pts.windows(2) {
            line(out, w[0], w[1], color);
        }
        for k in &s.keyframes {
            let c = k.position;
            let r = 8.0;
            line(out, c - DVec3::X * r, c + DVec3::X * r, color);
            line(out, c - DVec3::Y * r, c + DVec3::Y * r, color);
            line(out, c - DVec3::Z * r, c + DVec3::Z * r, color);
        }
        for l in &s.look {
            let c = l.point;
            let r = 12.0;
            line(out, c - DVec3::new(r, r, 0.0), c + DVec3::new(r, r, 0.0), CAMERA_COLOR);
            line(out, c - DVec3::new(r, -r, 0.0), c + DVec3::new(r, -r, 0.0), CAMERA_COLOR);
        }
        if sel {
            let pose = s.sample(rt.playhead);
            let (f, u, l) = (pose.forward(), pose.up(), pose.left());
            let d = 48.0;
            let h = d * (pose.fov.to_radians() * 0.5).tan();
            let w = h * s.lens.ratio();
            let corners = [f * d + u * h + l * w, f * d + u * h - l * w, f * d - u * h - l * w, f * d - u * h + l * w];
            for (i, c) in corners.iter().enumerate() {
                line(out, pose.pos, pose.pos + *c, CAMERA_COLOR);
                line(out, pose.pos + *c, pose.pos + corners[(i + 1) % 4], CAMERA_COLOR);
            }
            line(out, pose.pos + u * h, pose.pos + u * (h * 1.6) + f * d, CAMERA_COLOR);
        }
    }
}

impl OverlayLayer for CinematicLayer {
    fn name(&self) -> &'static str {
        "cinematic"
    }

    fn add(&self, state: &AppState, _view: &ViewInfo, out: &mut Overlay) {
        cinematic_lines(state, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_only_when_the_layer_is_on() {
        let mut state = hp_app::testing::test_state();
        let mut p = hp_cine::CineProject::default();
        let mut s = hp_cine::Shot::new("shot1", "a");
        s.keyframes = vec![
            hp_cine::Keyframe::default(),
            hp_cine::Keyframe { time: 1.0, position: DVec3::X * 256.0, ..Default::default() },
        ];
        p.shots.push(s);
        state.runtime.cine.project = Some(p);
        state.runtime.cine.selected = Some("shot1".into());
        let mut o = Overlay::default();
        cinematic_lines(&state, &mut o);
        assert!(o.lines_on_top.is_empty());
        state.runtime.cine.layer = true;
        cinematic_lines(&state, &mut o);
        assert!(o.lines_on_top.len() > SAMPLES);
    }
}
