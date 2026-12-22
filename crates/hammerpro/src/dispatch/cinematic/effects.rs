//! Cinematic frame effects (stage 8): environment keys (wind, water, fog), depth of field and motion blur.
//!
//! - Environment: the shot's environment keys give a wind time, strength and direction and a water time for the
//!   renderer (separate from the scene clock), and override the fog (density, colour) for this frame only.
//! - Depth of field: after the frame renders, its depth buffer is read back from the GPU, turned into distances,
//!   then into a circle of confusion per pixel (thin lens, focal length from the FOV) and blurred with a
//!   deterministic gather blur (CPU, all cores).
//! - Motion blur: the frame is rendered at N sub-frame times spread over the open shutter on the cinematic
//!   clock and averaged (integer maths): the same take always gives the same bytes.

use hp_app::AppState;
use hp_cine::{Lens, Pose, Shot};

use super::render::{self, R};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DofFrame {
    pub focus: f64,
    pub f_stop: f64,
    pub sensor_mm: f64,
    pub max_blur_px: f64,
    pub samples: usize,
}

/// Effects of one cinematic frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FrameFx {
    pub env: Option<hp_cine::env::EnvSample>,
    pub dof: Option<DofFrame>,
}

impl FrameFx {
    /// The effects of `shot` at shot time `t` (take clock `clock`).
    pub(crate) fn for_shot(shot: &Shot, t: f64, clock: f64) -> Self {
        let env = (!shot.env.is_empty()).then(|| shot.env.sample(t, clock));
        let dof = shot.dof.as_ref().filter(|d| d.enabled).and_then(|d| {
            Some(DofFrame {
                focus: shot.focus_at(t)?,
                f_stop: d.f_stop.clamp(0.5, 64.0),
                sensor_mm: d.sensor_height_mm.clamp(1.0, 100.0),
                max_blur_px: d.max_blur_px.clamp(0.0, 128.0),
                samples: d.quality.samples(),
            })
        });
        Self { env, dof }
    }

    fn fog(&self) -> bool {
        self.env.is_some_and(|e| e.fog_density.is_some() || e.fog_color.is_some())
    }
}

/// Wind and water times for the renderer, and fog on when the fog is keyed.
pub(crate) fn apply_env_options(o: &mut hp_render::ViewOptions, fx: &FrameFx) {
    let Some(e) = &fx.env else { return };
    o.wind_time = Some(e.wind_time.rem_euclid(3600.0) as f32);
    o.wind_strength = e.wind_strength as f32;
    o.wind_dir_deg = e.wind_dir.map(|d| d as f32);
    o.water_time = Some(e.water_time.rem_euclid(3600.0) as f32);
    if fx.fog() {
        o.show_fog = true;
    }
}

/// Overrides the fog for this frame; returns the environment to restore.
pub(crate) fn apply_env_fog(r: &mut hp_render::Renderer, fx: &FrameFx) -> Option<hp_render::Environment> {
    let e = fx.env.filter(|_| fx.fog())?;
    let base = r.environment();
    let mut env = base;
    let mut fog = env.fog.unwrap_or(hp_render::Fog {
        color: [0.6, 0.62, 0.66],
        color2: [0.6, 0.62, 0.66],
        dir: [1.0, 0.0, 0.0],
        blend: false,
        start: 0.0,
        end: 2048.0,
        max_density: 0.6,
        far_z: 0.0,
    });
    if let Some(d) = e.fog_density {
        let d = d.max(0.0) as f32;
        if d > 1e-3 {
            fog.max_density = (fog.max_density * d).clamp(0.0, 1.0);
            fog.start /= d;
            fog.end = (fog.end / d).max(fog.start + 1.0);
        } else {
            fog.max_density = 0.0;
        }
    }
    if let Some(c) = e.fog_color {
        let c = c.map(|v| (v / 255.0).clamp(0.0, 1.0) as f32);
        fog.color = c;
        fog.color2 = c;
    }
    env.fog = Some(fog);
    r.set_environment(env);
    Some(base)
}

/// The depth buffer of the view just rendered, when the frame has depth of field.
pub(crate) fn read_depth(r: &hp_render::Renderer, view: u32, fx: &FrameFx) -> Option<(u32, u32, Vec<f32>)> {
    fx.dof.as_ref()?;
    match r.read_view_depth(view) {
        Ok(d) => Some(d),
        Err(e) => {
            log::warn!("cinematic depth of field: depth readback failed: {e}");
            None
        }
    }
}

/// Applies depth of field to the image area.
pub(crate) fn apply_dof(inner: image::RgbaImage, depth: Option<(u32, u32, Vec<f32>)>, params: &hp_render::ViewParams, fx: &FrameFx) -> image::RgbaImage {
    let (Some(d), Some((dw, dh, z))) = (&fx.dof, depth) else { return inner };
    let (w, h) = (inner.width(), inner.height());
    let hp_render::ViewKind::Perspective { near, far, fov_y_deg, .. } = &params.kind else { return inner };
    if dw != w || dh != h || z.len() != (w * h) as usize {
        return inner;
    }
    let lin: Vec<f64> = z.iter().map(|v| hp_cine::dof::linear_depth(*v, f64::from(*near), f64::from(*far))).collect();
    let focal = hp_cine::dof::focal_length_mm(f64::from(*fov_y_deg), d.sensor_mm);
    let max_r = d.max_blur_px * f64::from(h) / 1080.0;
    let radius = hp_cine::dof::coc_map(&lin, d.focus, focal, d.f_stop, d.sensor_mm, h, max_r);
    let out = hp_cine::dof::blur(inner.as_raw(), w, h, &radius, &lin, d.samples);
    image::RgbaImage::from_raw(w, h, out).unwrap_or(inner)
}

/// Renders one frame of a shot with every effect: environment keys, depth of field and (when `motion_blur`)
/// the shot's motion blur. `t` is shot time, `clock` the take's clock time.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_shot_frame(state: &mut AppState, view: u32, shot: &Shot, t: f64, clock: f64, fps: u32, size: [u32; 2], motion_blur: bool) -> R<image::RgbaImage> {
    let times = match shot.motion_blur.as_ref().filter(|m| m.enabled && motion_blur) {
        Some(m) => m.subframe_times(t, fps),
        None => vec![t],
    };
    if times.len() == 1 {
        return render_fx(state, view, &shot.sample(t), &shot.lens, size, clock, &FrameFx::for_shot(shot, t, clock));
    }
    let mut frames = Vec::with_capacity(times.len());
    for st in &times {
        let c = clock + (st - t);
        let img = render_fx(state, view, &shot.sample(*st), &shot.lens, size, c, &FrameFx::for_shot(shot, *st, c))?;
        frames.push(img.into_raw());
    }
    let avg = hp_cine::motion::accumulate(&frames);
    image::RgbaImage::from_raw(size[0], size[1], avg).ok_or_else(|| "motion blur: bad frame size".to_owned())
}

fn render_fx(state: &mut AppState, view: u32, pose: &Pose, lens: &Lens, size: [u32; 2], time: f64, fx: &FrameFx) -> R<image::RgbaImage> {
    render::render_pose_fx(state, view, pose, lens, size, time, fx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec3;

    #[test]
    fn frame_effects_follow_the_shot() {
        let mut s = Shot::new("s", "s");
        s.keyframes = vec![
            hp_cine::Keyframe { focus: Some(100.0), ..Default::default() },
            hp_cine::Keyframe { time: 2.0, position: DVec3::X * 100.0, focus: Some(300.0), ..Default::default() },
        ];
        assert_eq!(FrameFx::for_shot(&s, 1.0, 1.0), FrameFx::default(), "no effects by default");
        s.dof = Some(hp_cine::dof::DofSettings::default());
        let fx = FrameFx::for_shot(&s, 1.0, 1.0);
        let d = fx.dof.unwrap();
        assert!((d.focus - 200.0).abs() < 1.0, "focus pull follows the focus track: {}", d.focus);
        s.env.keys.push(hp_cine::env::EnvKey { fog_density: Some(2.0), wind_strength: Some(3.0), ..Default::default() });
        let fx = FrameFx::for_shot(&s, 1.0, 1.0);
        let mut o = hp_render::ViewOptions::default();
        apply_env_options(&mut o, &fx);
        assert!(o.show_fog && o.wind_strength == 3.0 && o.wind_time == Some(1.0) && o.water_time == Some(1.0));
    }
}
