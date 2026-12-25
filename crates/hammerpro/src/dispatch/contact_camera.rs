//! CSEET Precision Placement: the contact camera. A small window beside the views that looks along the nearest
//! contact, so the gap is seen in profile. A 1 degree lens from far away: flat like an orthographic view.

use egui::{Align2, Color32, FontId, Rect, Sense, Vec2, pos2, vec2};
use glam::{DMat4, DVec3};
use hp_app::i18n::TrTable;
use hp_app::runtime::contact_live::{LiveReport, LiveScene, distance_text};
use hp_app::view::{Camera2d, Camera3d, ViewInfo};
use hp_app::{AppState, ViewKind, t};
use hp_render::{Overlay, OverlayTri, RenderMode, ViewOptions, ViewParams};
use hp_shape::TriMesh;
use hp_shape::contact::ContactScene;
use hp_ui_viewports::layers::contact_live as draw;
use hp_ui_viewports::overlay::thick_line_on_top;

use crate::app::HammerProApp;

const VIEWS: [u32; 2] = [0x43_43, 0x43_44];
const LENS_DEG: f64 = 1.0;
const MIN_HALF: f64 = 0.35;
/// The camera is a second look at the scene: 30 pictures per second are enough and keep the drag quick.
const PACE: std::time::Duration = std::time::Duration::from_millis(33);

pub(crate) const TR: TrTable = &[
    ("contact.camera.title", "Contact camera", "Cam\u{e9}ra de contact"),
    ("contact.camera.freeze", "Freeze angle", "Figer l'angle"),
    (
        "contact.camera.freeze_tip",
        "Keep looking from this side while the object moves",
        "Garder ce c\u{f4}t\u{e9} pendant le d\u{e9}placement de l'objet",
    ),
    ("contact.camera.second", "Second camera", "Deuxi\u{e8}me cam\u{e9}ra"),
    (
        "contact.camera.second_tip",
        "Another view at right angles to the first",
        "Une autre vue, perpendiculaire \u{e0} la premi\u{e8}re",
    ),
    (
        "contact.camera.nothing",
        "Select or move an object near a surface",
        "S\u{e9}lectionnez ou d\u{e9}placez un objet pr\u{e8}s d'une surface",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Side {
    pub(crate) look: DVec3,
    pub(crate) up: DVec3,
}

#[derive(Clone, Debug, PartialEq)]
struct Shot {
    eye: DVec3,
    side: Side,
    half: f64,
    size: [u32; 2],
    distance: f64,
    revision: u64,
    textures: u64,
}

#[derive(Debug, Default)]
pub(crate) struct ContactCamera {
    frozen: Option<[Side; 2]>,
    half: f64,
    shots: [Option<Shot>; 2],
    drawn: [Option<std::time::Instant>; 2],
    open: bool,
}

/// The two sides a contact is seen from: along the surface, then at right angles to it.
pub(crate) fn sides(normal: DVec3, eye_forward: DVec3) -> [Side; 2] {
    let n = normal.normalize_or(DVec3::Z);
    let flat = eye_forward.with_z(0.0);
    let toward = |v: DVec3| if v.dot(eye_forward) < 0.0 { -v } else { v };
    let level = n.cross(DVec3::Z);
    if level.length() < 0.05 {
        // A floor or a ceiling: from the side the mapper looks from, then turned by 90 degrees.
        let look = flat.normalize_or(DVec3::Y);
        return [Side { look, up: DVec3::Z }, Side { look: toward(look.cross(DVec3::Z)), up: DVec3::Z }];
    }
    let look = toward(level.normalize());
    let along = n.cross(look).normalize();
    [Side { look, up: DVec3::Z }, Side { look: if along.z > 0.0 { -along } else { along }, up: n }]
}

/// Half the height of the picture: closer as the gap gets smaller, never closer than a fraction of the object.
pub(crate) fn half_height(distance: f64, object: f64) -> f64 {
    (distance.abs() * 2.5).clamp((object * 0.02).max(MIN_HALF), (object * 0.8).max(4.0))
}

pub(crate) fn dialog(app: &mut HammerProApp, ctx: &egui::Context) {
    let s = &app.state.settings.placement.contact;
    if !s.camera {
        if std::mem::take(&mut app.pkg.contact_camera.open) {
            app.pkg.contact_camera = ContactCamera::default();
            if let Some(gfx) = app.state.gfx.as_mut() {
                VIEWS.into_iter().for_each(|v| gfx.renderer.remove_view(v));
            }
        }
        return;
    }
    let (mut second, mut open) = (s.camera_second, true);
    let cam = &mut app.pkg.contact_camera;
    cam.open = true;
    let state = &mut app.state;
    let shared = state.runtime.contact_live.lock();
    let report = shared.report.clone().filter(|r| r.distance.is_some());
    let object = shared.scene.as_ref().map_or(16.0, |l| l.scene.moving().bounds().size().max_element());
    let scene = shared.scene.clone();
    drop(shared);
    let drag = state.runtime.contact_live.drag.as_ref().map_or(DMat4::IDENTITY, |d| d.matrix);
    let area = ctx.content_rect();
    egui::Window::new(t!("contact.camera.title"))
        .id(egui::Id::new("contact_camera"))
        .open(&mut open)
        .default_pos(area.right_bottom() - vec2(700.0, 420.0))
        .default_size(vec2(320.0, 300.0))
        .min_size(vec2(220.0, 180.0))
        .resizable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let mut frozen = cam.frozen.is_some();
                let now = report.as_ref().map(|r| sides(r.normal, state.cameras.cam3d.forward()));
                ui.add_enabled_ui(now.is_some() || frozen, |ui| {
                    let r = ui.checkbox(&mut frozen, t!("contact.camera.freeze"));
                    if r.on_hover_text(t!("contact.camera.freeze_tip")).changed() {
                        cam.frozen = if frozen { now } else { None };
                    }
                });
                ui.checkbox(&mut second, t!("contact.camera.second"))
                    .on_hover_text(t!("contact.camera.second_tip"));
            });
            let space = ui.available_size().max(vec2(200.0, 140.0));
            let Some(r) = report else {
                ui.allocate_ui(space, |ui| {
                    ui.centered_and_justified(|ui| ui.weak(t!("contact.camera.nothing")));
                });
                return;
            };
            let sides = cam.frozen.unwrap_or_else(|| sides(r.normal, state.cameras.cam3d.forward()));
            let goal = half_height(r.distance.unwrap_or(0.0), object);
            cam.half = if cam.half <= 0.0 { goal } else { cam.half + (goal - cam.half) * 0.35 };
            if (cam.half - goal).abs() < goal * 0.01 {
                cam.half = goal;
            } else {
                ui.ctx().request_repaint();
            }
            let count = if second { 2 } else { 1 };
            let each = vec2(space.x, (space.y - 4.0 * (count - 1) as f32) / count as f32);
            for i in 0..count {
                let (rect, _) = ui.allocate_exact_size(each, Sense::hover());
                picture(ui, state, cam, i, rect, sides[i], &r, object, scene.as_ref().map(|l| (l, l.pose(&drag))));
            }
        });
    let s = &mut state.settings.placement.contact;
    if !open || second != s.camera_second {
        s.camera = open;
        s.camera_second = second;
        state.settings_dirty = true;
    }
}

/// Where a plane cuts a mesh.
pub(crate) fn section(m: &TriMesh, pose: Option<&DMat4>, at: DVec3, n: DVec3, radius: f64) -> Vec<[DVec3; 2]> {
    let mut out = Vec::new();
    for i in 0..m.tris.len() {
        let t = m.tri(i).map(|p| pose.map_or(p, |x| x.transform_point3(p)));
        let d = t.map(|p| (p - at).dot(n));
        let mut ends = Vec::with_capacity(3);
        for k in 0..3 {
            let (a, b) = (k, (k + 1) % 3);
            if (d[a] < 0.0) != (d[b] < 0.0) {
                ends.push(t[a].lerp(t[b], d[a] / (d[a] - d[b])));
            }
        }
        if let [a, b] = ends[..] {
            let near = (at - a).dot(b - a) / (b - a).length_squared().max(1e-12);
            if a.lerp(b, near.clamp(0.0, 1.0)).distance_squared(at) <= radius * radius {
                out.push([a, b]);
                if out.len() >= 4000 {
                    break;
                }
            }
        }
    }
    out
}

/// Both surfaces cut through the contact point, so the gap has two clear edges.
#[allow(clippy::too_many_arguments)]
fn profile(
    scene: &ContactScene,
    pose: &DMat4,
    r: &LiveReport,
    at: DVec3,
    look: DVec3,
    half: f64,
    view: &ViewInfo,
    out: &mut Overlay,
) {
    let radius = half * 4.0;
    for receiver in scene.receivers().iter().filter(|x| Some(x.id) == r.receiver) {
        let m = receiver.mesh();
        for i in 0..m.tris.len() {
            let t = m.tri(i);
            // The inside of a cut body: drawn dark, so it reads as solid.
            if m.normals[i].dot(look) > 0.0 && t.iter().any(|p| (*p - at).dot(look) > 0.0) {
                let shade = 0.2 + 0.12 * m.normals[i].z.abs() as f32;
                out.triangles.push(OverlayTri { p: t.map(|p| p.as_vec3().to_array()), color: [shade, shade, shade * 1.1, 1.0] });
            }
            if out.triangles.len() > 8000 {
                break;
            }
        }
        for [a, b] in section(m, None, at, look, radius) {
            thick_line_on_top(out, view, a, b, [0.92, 0.95, 1.0, 1.0]);
        }
    }
    for [a, b] in section(scene.moving().mesh(), Some(pose), at, look, radius) {
        thick_line_on_top(out, view, a, b, [1.0, 0.62, 0.2, 1.0]);
    }
}

#[allow(clippy::too_many_arguments)]
fn picture(
    ui: &egui::Ui,
    state: &mut AppState,
    cam: &mut ContactCamera,
    i: usize,
    rect: Rect,
    side: Side,
    r: &LiveReport,
    object: f64,
    scene: Option<(&LiveScene, DMat4)>,
) {
    let ppp = ui.ctx().pixels_per_point();
    let size = [(rect.width() * ppp).round().max(8.0) as u32, (rect.height() * ppp).round().max(8.0) as u32];
    let center = r.on_moving.midpoint(r.on_receiver);
    let away = cam.half / (LENS_DEG * 0.5).to_radians().tan();
    let eye = center - side.look * away;
    let xray = state.settings.placement.contact.xray;
    let revision = state.doc.revision();
    let Some(gfx) = state.gfx.as_mut() else { return };
    let distance = r.distance.unwrap_or(0.0);
    let textures = gfx.renderer.texture_generation();
    let shot = Shot { eye, side, half: cam.half, size, distance, revision, textures };
    let early = cam.shots[i].is_some() && cam.drawn[i].is_some_and(|t| t.elapsed() < PACE);
    let changed = cam.shots[i].as_ref() != Some(&shot);
    if changed && early {
        ui.ctx().request_repaint_after(PACE);
    }
    if changed && !early {
        let mut cam3d = Camera3d { pos: eye, fov_y_deg: LENS_DEG, near: 0.1, far: away * 2.0, ..Camera3d::default() };
        cam3d.look_at(center);
        let info = ViewInfo {
            index: 0,
            kind: ViewKind::Perspective,
            rect: Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(rect.width(), rect.height())),
            cam3d,
            cam2d: Camera2d::default(),
            pixels_per_point: ppp,
            grid: 1.0,
        };
        let mut overlay = Overlay::default();
        if let Some((live, pose)) = scene {
            profile(&live.scene, &pose, r, center, side.look, cam.half, &info, &mut overlay);
        }
        draw::draw_report(&LiveReport { landing: None, ..r.clone() }, xray, &info, &mut overlay);
        let f = |v: DVec3| v.as_vec3().to_array();
        // What stands farther in front than the object itself is cut away.
        let near = (away - object * 1.1).max(away * 0.02);
        let params = ViewParams {
            size,
            kind: hp_render::ViewKind::Perspective {
                eye: f(eye),
                forward: f(side.look),
                up: f(side.up),
                fov_y_deg: LENS_DEG as f32,
                near: near as f32,
                far: (away + object * 1.1 + 1.0) as f32,
            },
            mode: RenderMode::Textured,
            grid: None,
            background: [0.13, 0.14, 0.16],
            selection_color: [1.0, 1.0, 1.0, 0.0],
            show_sprites: false,
            show_models: true,
            msaa: state.settings.view.msaa,
            game_pixel_grid: false,
        };
        let _span = hp_app::runtime::Span::new("contact_camera");
        gfx.renderer.set_view_options(VIEWS[i], ViewOptions { show_sky: false, ..ViewOptions::default() });
        if gfx.renderer.pipelines_ready(params.msaa) {
            gfx.renderer.render_view(VIEWS[i], &params, &overlay);
            cam.shots[i] = Some(shot);
            cam.drawn[i] = Some(std::time::Instant::now());
        }
    }
    let painter = ui.painter_at(rect);
    if let Some(tex) = gfx.view_egui_texture(VIEWS[i]) {
        painter.image(tex, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    let color = draw::color32(r.state);
    let text = draw::label(r).unwrap_or_else(|| distance_text(distance));
    let galley = painter.layout_no_wrap(text, FontId::proportional(15.0), color);
    let plate = Align2::CENTER_BOTTOM.anchor_size(rect.center_bottom() - vec2(0.0, 6.0), galley.size() + vec2(14.0, 6.0));
    painter.rect_filled(plate, 4, Color32::from_black_alpha(190));
    painter.galley(plate.min + vec2(7.0, 3.0), galley, color);
    painter.rect_stroke(rect, 2, egui::Stroke::new(1.0, color.gamma_multiply(0.7)), egui::StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_cameras_see_the_gap_in_profile() {
        let forward = DVec3::new(0.6, 0.7, -0.4).normalize();
        for n in [DVec3::Z, -DVec3::Z, DVec3::X, -DVec3::Y, DVec3::new(0.3, 0.2, 0.93).normalize()] {
            let [a, b] = sides(n, forward);
            for s in [a, b] {
                assert!(s.look.dot(n).abs() < 1e-9, "{n:?} {s:?}: looks along the surface");
                assert!(s.look.cross(s.up).length() > 0.1);
            }
            assert!(a.look.dot(b.look).abs() < 1e-9, "at right angles");
        }
    }

    #[test]
    fn a_cut_box_gives_its_outline() {
        let m = TriMesh::convex_box(DVec3::ZERO, DVec3::splat(8.0), 0);
        let at = DVec3::new(4.0, 4.0, 8.0);
        let cut = section(&m, None, at, DVec3::Y, 100.0);
        let length: f64 = cut.iter().map(|[a, b]| a.distance(*b)).sum();
        assert!((length - 32.0).abs() < 1e-9, "{length}");
        assert!(section(&m, None, at, DVec3::Y, 1.0).len() < cut.len());
    }

    #[test]
    fn the_picture_gets_closer_as_the_gap_closes() {
        assert!(half_height(8.0, 40.0) > half_height(1.0, 40.0));
        assert!(half_height(1.0, 40.0) > half_height(0.0, 40.0));
        assert!(half_height(0.0, 1.0) >= MIN_HALF);
        assert!(half_height(500.0, 40.0) <= 32.0);
    }
}
