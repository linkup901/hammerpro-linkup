//! Clean capture: renders a cinematic camera into a persistent offscreen view with the cinematic policy
//! (game look, tool textures hidden, no icons, no editor objects, no grid, no selection, no editor
//! overlays). The map is never modified: only the renderer's scene display changes, and only while
//! capturing.

use glam::DVec3;
use hp_app::AppState;
use hp_app::runtime::helpers::{SceneDisplay, publish_scene_display};
use hp_app::state::{AssetStatus, SceneOptions};
use hp_cine::{Lens, Pose};
use hp_render::{Overlay, ViewOptions, ViewParams};
use hp_ui_viewports::params::{RenderConfig, quality_for, tone_for};

/// The persistent offscreen cinematic view.
pub(crate) const CINE_VIEW: u32 = 0x4349_4E45;
/// Views used by scouting captures (grid, panorama, overview) so they never resize the main one.
pub(crate) const SCOUT_VIEW: u32 = 0x4349_4E46;

pub(crate) type R<T> = Result<T, String>;

/// Scene options while capturing (also returned by `AppState::scene_options` during a render job, so the
/// editor views do not switch the scene back and forth between frames).
pub(crate) fn capture_scene_options(state: &AppState) -> SceneOptions {
    hp_app::cinematic::capture_scene_options(state)
}

/// The scene display while capturing: like the player view (game look), with overlays and ropes.
pub(crate) fn capture_display() -> SceneDisplay {
    SceneDisplay {
        overlays: true,
        ropes: true,
        simulate_ropes: false,
        editor_objects: false,
        entity_icons: false,
        game_look: true,
    }
}

fn lit(state: &AppState) -> bool {
    state.runtime.cine.project.as_ref().is_none_or(|p| p.render.lit)
}

/// Starts clean capture (idempotent).
pub(crate) fn begin(state: &mut AppState) {
    state.runtime.cine.capturing = true;
    publish_scene_display(capture_display());
}

/// Ends clean capture unless a render job still runs: the next frame publishes the editor's display again.
pub(crate) fn end(state: &mut AppState) {
    if state.runtime.cine.queue.busy() {
        return;
    }
    state.runtime.cine.capturing = false;
    let game_look = state.runtime.lab.player.active;
    publish_scene_display(SceneDisplay { game_look, ..SceneDisplay::from_settings(&state.settings) });
}

/// Syncs the scene for capture and says whether every model and material it needs is loaded.
pub(crate) fn sync_ready(state: &mut AppState) -> bool {
    let opts = capture_scene_options(state);
    let AppState { assets, doc, gfx, .. } = state;
    let Some(gfx) = gfx.as_mut() else { return false };
    assets.sync_scene(doc, gfx, &opts);
    let mounting = assets.status() == AssetStatus::Mounting;
    !mounting && !assets.busy() && assets.scene_prepared()
}

/// Syncs until the scene is ready or `max_seconds` passed. Returns (ready, waited).
pub(crate) fn wait_ready(state: &mut AppState, max_seconds: f64) -> (bool, bool) {
    let start = std::time::Instant::now();
    let mut waited = false;
    loop {
        if sync_ready(state) {
            return (true, waited);
        }
        if start.elapsed().as_secs_f64() >= max_seconds {
            return (false, waited);
        }
        waited = true;
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

/// Up vector of a pose (roll included), for the renderer.
fn up_of(p: &Pose) -> DVec3 {
    p.up().normalize_or(DVec3::Z)
}

fn view_options(cfg: &RenderConfig, time: f64) -> ViewOptions {
    let mut o = cfg.options_3d;
    o.grid_3d = None;
    o.selection_outline = false;
    o.screen_fade = [0.0; 4];
    o.fade_modulate = false;
    o.walkable = false;
    o.walk_marks = false;
    o.collision_models = false;
    o.collision_only = false;
    o.game_wireframe = 0;
    o.force_opaque = false;
    o.cull_radius = 0.0;
    o.compiled_lighting = false;
    o.occlusion_culling = false;
    o.light_cap = 0;
    o.fog_volume_inside = o.fog_volumes;
    o.fog_volumes = false;
    o.time = (time.rem_euclid(3600.0)) as f32;
    o
}

fn render_mode(state: &AppState) -> hp_render::RenderMode {
    if lit(state) { hp_render::RenderMode::Lit } else { hp_render::RenderMode::Textured }
}

/// Renders a camera into an image of exactly `size`, letterboxed to the lens aspect. `time` is the
/// cinematic clock (animated materials, water, sway and the sky read it).
pub(crate) fn render_pose(state: &mut AppState, view: u32, pose: &Pose, lens: &Lens, size: [u32; 2], time: f64) -> R<image::RgbaImage> {
    let [w, h] = size;
    if !(16..=8192).contains(&w) || !(16..=8192).contains(&h) {
        return Err(format!("{w}x{h}: width and height must be 16 to 8192"));
    }
    if !pose.pos.is_finite() || !pose.rot.is_finite() {
        return Err("the camera is not finite".into());
    }
    let [ax, ay, aw, ah] = hp_cine::path::active_area(w, h, lens.ratio());
    let cfg = RenderConfig::from_state(state);
    let near = if lens.near.is_finite() { lens.near.clamp(0.1, 1024.0) } else { 4.0 };
    let forward = pose.forward().normalize_or(DVec3::X);
    let params = ViewParams {
        size: [aw, ah],
        kind: hp_render::ViewKind::Perspective {
            eye: pose.pos.as_vec3().to_array(),
            forward: forward.as_vec3().to_array(),
            up: up_of(pose).as_vec3().to_array(),
            fov_y_deg: pose.fov.clamp(1.0, 170.0) as f32,
            near: near as f32,
            far: cfg.far.max(near * 2.0) as f32,
        },
        mode: render_mode(state),
        grid: None,
        background: cfg.background_3d,
        selection_color: [cfg.selection[0], cfg.selection[1], cfg.selection[2], 0.0],
        show_sprites: true,
        show_models: true,
        msaa: cfg.msaa,
        game_pixel_grid: false,
    };
    render_params(state, view, &params, &cfg, lens, time, [w, h], [ax, ay])
}

/// Top-down orthographic capture centred on `center` (map overview).
pub(crate) fn render_top(state: &mut AppState, center: DVec3, pixels_per_unit: f64, size: [u32; 2]) -> R<image::RgbaImage> {
    let cfg = RenderConfig::from_state(state);
    let params = ViewParams {
        size,
        kind: hp_render::ViewKind::Ortho {
            axis: hp_render::OrthoAxis::Top,
            center: center.as_vec3().to_array(),
            pixels_per_unit: pixels_per_unit as f32,
        },
        mode: hp_render::RenderMode::Textured,
        grid: None,
        background: [0.0, 0.0, 0.0],
        selection_color: [cfg.selection[0], cfg.selection[1], cfg.selection[2], 0.0],
        show_sprites: false,
        show_models: true,
        msaa: cfg.msaa,
        game_pixel_grid: false,
    };
    let mut opts = cfg.options_2d;
    opts.grid_dotted = false;
    opts.sprites_2d_px = 0.0;
    opts.fill_selected_2d = 0.0;
    opts.vertex_dots_min_zoom = 0.0;
    opts.models_2d = hp_render::Models2d::Wireframe;
    let AppState { gfx, .. } = state;
    let gfx = gfx.as_mut().ok_or("the 3D renderer is not ready yet")?;
    gfx.renderer.set_view_options(SCOUT_VIEW, opts);
    gfx.renderer.render_view(SCOUT_VIEW, &params, &Overlay::default());
    let (pw, ph, px) = gfx.renderer.read_view_rgba8(SCOUT_VIEW).map_err(|e| format!("reading the image back failed: {e}"))?;
    gfx.renderer.remove_view(SCOUT_VIEW);
    let mut img = image::RgbaImage::from_raw(pw, ph, px).ok_or("bad image size")?;
    img.pixels_mut().for_each(|p| p.0[3] = 255);
    Ok(img)
}

#[allow(clippy::too_many_arguments)]
fn render_params(
    state: &mut AppState,
    view: u32,
    params: &ViewParams,
    cfg: &RenderConfig,
    lens: &Lens,
    time: f64,
    frame: [u32; 2],
    at: [u32; 2],
) -> R<image::RgbaImage> {
    let options = view_options(cfg, time);
    let mut tone = tone_for(&state.settings.render, &cfg.plan);
    tone.mode = hp_render::ToneMode::Fixed;
    tone.exposure = lens.exposure.filter(|e| e.is_finite()).unwrap_or(1.0).clamp(0.01, 64.0) as f32;
    let AppState { assets, gfx, .. } = state;
    let gfx = gfx.as_mut().ok_or("the 3D renderer is not ready yet")?;
    assets.note_view(view, params);
    gfx.renderer.set_tone_settings(tone);
    gfx.renderer.set_quality(quality_for(&cfg.plan, false));
    gfx.renderer.set_lazy_exposure(false);
    gfx.renderer.set_view_options(view, options);
    gfx.renderer.render_view(view, params, &Overlay::default());
    let (pw, ph, px) = gfx.renderer.read_view_rgba8(view).map_err(|e| format!("reading the image back failed: {e}"))?;
    let inner = image::RgbaImage::from_raw(pw, ph, px).ok_or("bad image size")?;
    let mut out = image::RgbaImage::from_pixel(frame[0], frame[1], image::Rgba([0, 0, 0, 255]));
    image::imageops::replace(&mut out, &inner, i64::from(at[0]), i64::from(at[1]));
    out.pixels_mut().for_each(|p| p.0[3] = 255);
    Ok(out)
}

pub(crate) fn png_bytes(img: &image::RgbaImage) -> R<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| format!("PNG encoding failed: {e}"))?;
    Ok(out.into_inner())
}

pub(crate) fn jpg_bytes(img: &image::RgbaImage, quality: u8) -> R<Vec<u8>> {
    let rgb = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
    let mut out = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&rgb)
        .map_err(|e| format!("JPEG encoding failed: {e}"))?;
    Ok(out.into_inner())
}

/// Tiles images into one sheet (`cols` per row, a gap between them).
pub(crate) fn tile(images: &[image::RgbaImage], cols: usize, gap: u32) -> image::RgbaImage {
    let cols = cols.max(1);
    let (tw, th) = images.first().map_or((1, 1), |i| (i.width(), i.height()));
    let rows = images.len().div_ceil(cols).max(1);
    let w = cols as u32 * tw + (cols as u32 + 1) * gap;
    let h = rows as u32 * th + (rows as u32 + 1) * gap;
    let mut sheet = image::RgbaImage::from_pixel(w, h, image::Rgba([24, 24, 24, 255]));
    for (i, img) in images.iter().enumerate() {
        let (c, r) = ((i % cols) as u32, (i / cols) as u32);
        image::imageops::replace(&mut sheet, img, i64::from(gap + c * (tw + gap)), i64::from(gap + r * (th + gap)));
    }
    sheet
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_policy_hides_editor_things_and_keeps_game_things() {
        let state = hp_app::testing::test_state();
        let o = capture_scene_options(&state);
        assert!(!o.show_tool_textures && o.show_models && o.show_helpers);
        let d = capture_display();
        assert!(d.game_look && !d.entity_icons && !d.editor_objects && d.overlays && d.ropes);
        let cfg = RenderConfig::from_state(&state);
        let v = view_options(&cfg, 7.25);
        assert!(v.grid_3d.is_none() && !v.selection_outline && !v.occlusion_culling && v.time == 7.25);
        assert!(!v.walkable && !v.collision_models && v.game_wireframe == 0);
    }

    #[test]
    fn tiles_sheets() {
        let a = image::RgbaImage::from_pixel(10, 5, image::Rgba([255, 0, 0, 255]));
        let s = tile(&[a.clone(), a.clone(), a], 2, 2);
        assert_eq!((s.width(), s.height()), (26, 16));
        assert_eq!(s.get_pixel(2, 2).0, [255, 0, 0, 255]);
        assert_eq!(s.get_pixel(0, 0).0, [24, 24, 24, 255]);
    }
}
