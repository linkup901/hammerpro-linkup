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

use super::effects::{self, FrameFx};

/// The persistent offscreen cinematic view.
pub(crate) const CINE_VIEW: u32 = 0x4349_4E45;
/// Views used by scouting captures (grid, panorama, overview, contact sheets) so they never resize the main one.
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
        lit_jeep_drop: 0,
    }
}

fn lit(state: &AppState) -> bool {
    state.runtime.cine.project.as_ref().is_none_or(|p| p.render.lit)
}

/// Starts clean capture (idempotent).
pub(crate) fn begin(state: &mut AppState) {
    if !state.runtime.cine.capturing {
        // Hold the editor at the full performance plan: an Auto drop (after slow frames) would change texture
        // limits and shadows in the middle of a take.
        let perf = &mut state.runtime.render.perf;
        state.runtime.cine.saved_perf = Some((perf.auto_level, perf.auto_locked));
        perf.auto_level = hp_app::runtime::PerfLevel::Full;
        perf.auto_locked = true;
    }
    state.runtime.cine.capturing = true;
    publish_scene_display(capture_display());
    // Full-resolution textures: what texture streaming holds back depends on the views drawn before.
    let mut d = hp_app::runtime::render::render_display();
    d.texture_streaming = false;
    hp_app::runtime::render::publish_render_display(d);
}

/// Ends clean capture unless a render job still runs: the next frame publishes the editor's display again.
pub(crate) fn end(state: &mut AppState) {
    // The workspace keeps capturing while it is open (its viewport is the capture).
    if state.runtime.cine.queue.busy() || state.runtime.cine.workspace {
        return;
    }
    state.runtime.cine.capturing = false;
    if let Some((level, locked)) = state.runtime.cine.saved_perf.take() {
        let perf = &mut state.runtime.render.perf;
        perf.auto_level = level;
        perf.auto_locked = locked;
    }
    let game_look = state.runtime.lab.player.active;
    publish_scene_display(SceneDisplay { game_look, ..SceneDisplay::from_settings(&state.settings) });
}

static CTX: std::sync::Mutex<Option<egui::Context>> = std::sync::Mutex::new(None);

/// The UI context (set every frame by the package tick): waits for assets run the asset frame step with it,
/// like the editor's frame loop, so loads, uploads and texture streaming progress during a long render call.
pub(crate) fn set_ctx(ctx: &egui::Context) {
    if let Ok(mut c) = CTX.lock()
        && c.is_none()
    {
        *c = Some(ctx.clone());
    }
}

fn ctx() -> Option<egui::Context> {
    CTX.lock().ok().and_then(|c| c.clone())
}

/// Syncs the scene for capture and says whether every model and material it needs is loaded.
pub(crate) fn sync_ready(state: &mut AppState, time: Option<f64>) -> bool {
    let opts = capture_scene_options(state);
    let ctx = ctx();
    // The lit preview's indirect light is baked in the background after a map opens (or an edit): shading
    // changes when it lands, so captures wait for it.
    let indirect_busy =
        state.runtime.lighting.indirect.phase == hp_app::runtime::IndirectPhase::Baking && opts.lighting_preview;
    let AppState { assets, doc, gfx, .. } = state;
    let Some(gfx) = gfx.as_mut() else { return false };
    if let Some(ctx) = &ctx {
        assets.begin_frame(ctx, Some(gfx));
    }
    // On the cinematic clock when a frame time is known: what this sync poses is what the next render shows.
    hp_app::cinematic::set_clock_override(time);
    assets.sync_scene(doc, gfx, &opts);
    hp_app::cinematic::set_clock_override(None);
    let mounting = assets.status() == AssetStatus::Mounting;
    let streaming = assets.texture_streaming();
    // Editor cubemaps bake a few faces per frame (and pause while a camera moves): reflections change until
    // every face is drawn, so captures wait for them.
    let mut cubes = gfx.renderer.cubemaps_waiting();
    if cubes {
        // Step them here too: a minimized editor draws no views, and views drive the cubemap steps.
        gfx.renderer.step_cubemaps(std::time::Duration::from_millis(40));
        cubes = gfx.renderer.cubemaps_waiting();
    }
    let waiting = assets.models_waiting();
    let reasons: Vec<String> = [
        (mounting, "game content mounting".to_owned()),
        (assets.busy(), "assets loading".to_owned()),
        (!assets.scene_prepared(), "scene preparing".to_owned()),
        (streaming.reduced > 0 || streaming.pending > 0, format!("{} textures at reduced size, {} streaming", streaming.reduced, streaming.pending)),
        (cubes, "editor cubemaps drawing".to_owned()),
        (indirect_busy, "indirect light baking".to_owned()),
        (waiting > 0, format!("{waiting} models or animations loading")),
    ]
    .into_iter()
    .filter_map(|(on, why)| on.then_some(why))
    .collect();
    let ready = reasons.is_empty();
    state.runtime.cine.waiting_for = reasons;
    ready
}

/// Syncs until the scene is ready or `max_seconds` passed. Returns (ready, waited).
pub(crate) fn wait_ready(state: &mut AppState, max_seconds: f64, time: Option<f64>) -> (bool, bool) {
    let start = std::time::Instant::now();
    let mut waited = false;
    loop {
        if sync_ready(state, time) {
            return (true, waited);
        }
        if start.elapsed().as_secs_f64() >= max_seconds {
            return (false, waited);
        }
        waited = true;
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

/// The render configuration of captures: always the full-quality plan. In Auto performance mode the editor
/// lowers its plan (sun shadows, shadow sizes...) after slow frames, which depends on what happened before.
fn capture_config(state: &mut AppState) -> RenderConfig {
    let saved = state.settings.render.performance_mode;
    state.settings.render.performance_mode = hp_app::settings::PerformanceMode::Off;
    let cfg = RenderConfig::from_state(state);
    state.settings.render.performance_mode = saved;
    cfg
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
    o.model_lods = false;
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
    render_pose_with(state, view, pose, lens, size, time, false, &FrameFx::default())
}

/// Like `render_pose`, with frame effects (environment keys, depth of field).
pub(crate) fn render_pose_fx(state: &mut AppState, view: u32, pose: &Pose, lens: &Lens, size: [u32; 2], time: f64, fx: &FrameFx) -> R<image::RgbaImage> {
    render_pose_with(state, view, pose, lens, size, time, false, fx)
}

#[allow(clippy::too_many_arguments)]
/// `overview`: no sky, no 3D skybox and no fog (a view of the map from far above).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_pose_with(state: &mut AppState, view: u32, pose: &Pose, lens: &Lens, size: [u32; 2], time: f64, overview: bool, fx: &FrameFx) -> R<image::RgbaImage> {
    let [w, h] = size;
    if !(16..=8192).contains(&w) || !(16..=8192).contains(&h) {
        return Err(format!("{w}x{h}: width and height must be 16 to 8192"));
    }
    if !pose.pos.is_finite() || !pose.rot.is_finite() {
        return Err("the camera is not finite".into());
    }
    let [ax, ay, aw, ah] = hp_cine::path::active_area(w, h, lens.ratio());
    let cfg = capture_config(state);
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
            // Cinematic shots see the whole map (the editor's far plane is a viewing comfort setting).
            far: cfg.far.max(65536.0) as f32,
        },
        mode: render_mode(state),
        grid: None,
        background: cfg.background_3d,
        // Negative alpha: no selection outlines or boxes in takes (whatever is selected in the editor).
        selection_color: [cfg.selection[0], cfg.selection[1], cfg.selection[2], -1.0],
        show_sprites: true,
        show_models: true,
        msaa: cfg.msaa,
        game_pixel_grid: false,
    };
    render_params(state, view, &params, &cfg, lens, time, [w, h], [ax, ay], overview, fx)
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
    overview: bool,
    fx: &FrameFx,
) -> R<image::RgbaImage> {
    let mut options = view_options(cfg, time);
    options.sky_in_place = false;
    effects::apply_env_options(&mut options, fx);
    if overview {
        options.show_sky = false;
        options.show_sky_3d = false;
        options.show_fog = false;
        options.sun_glow = false;
    }
    let mut tone = tone_for(&state.settings.render, &cfg.plan);
    tone.mode = hp_render::ToneMode::Fixed;
    tone.exposure = lens.exposure.filter(|e| e.is_finite()).unwrap_or(1.0).clamp(0.01, 64.0) as f32;
    let particles = state.runtime.cine.project.as_ref().is_some_and(|p| p.render.particles);
    let opts = capture_scene_options(state);
    let AppState { assets, doc, gfx, .. } = state;
    let gfx = gfx.as_mut().ok_or("the 3D renderer is not ready yet")?;
    // Two passes of sync + render: the first brings what trails by one render (shadows of models posed
    // this frame, deferred uploads) up to date; the second is the frame. Measured: a single render after a
    // time change differs from the next one, which is stable whatever was rendered before.
    for _ in 0..2 {
        assets.note_view(view, params);
        // Sync on the cinematic clock: animated models and light styles are posed at `time`.
        hp_app::cinematic::set_clock_override(Some(time));
        assets.sync_scene(doc, gfx, &opts);
        hp_app::cinematic::set_clock_override(None);
        if !particles {
            // Particle previews simulate on wall time: left out unless the project asks for them.
            gfx.renderer.set_particles(&[]);
            gfx.renderer.set_particle_models(&[]);
        }
        gfx.renderer.set_tone_settings(tone);
        gfx.renderer.set_quality(quality_for(&cfg.plan, false));
        gfx.renderer.set_lazy_exposure(false);
        gfx.renderer.set_view_options(view, options);
        // Every local light shadow drawn this frame, from a fresh light choice: no state from earlier frames.
        gfx.renderer.set_complete_shadows(true);
        let saved_env = effects::apply_env_fog(&mut gfx.renderer, fx);
        gfx.renderer.render_view(view, params, &Overlay::default());
        if let Some(e) = saved_env {
            gfx.renderer.set_environment(e);
        }
        gfx.renderer.set_complete_shadows(false);
    }
    let depth = effects::read_depth(&gfx.renderer, view, fx);
    let (pw, ph, px) = gfx.renderer.read_view_rgba8(view).map_err(|e| format!("reading the image back failed: {e}"))?;
    let inner = image::RgbaImage::from_raw(pw, ph, px).ok_or("bad image size")?;
    let inner = effects::apply_dof(inner, depth, params, fx);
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
