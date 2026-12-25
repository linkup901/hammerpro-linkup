//! CSEET Precision Placement: draws Contact Assist (colours, contact area, distance, X-ray, landing place).

use egui::{Align2, Color32, vec2};
use glam::DVec3;
use hp_app::i18n::TrTable;
use hp_app::runtime::contact_live::{ContactState, LivePart, LiveReport, Tri, distance_text};
use hp_app::view::ViewInfo;
use hp_app::{AppState, t};
use hp_render::{Overlay, OverlayLine, OverlayPoint, OverlayTri};

use crate::overlay::{pixel_world_size, thick_line_on_top};
use crate::paint;

pub(crate) const TR: TrTable = &[
    ("contact.live.separated", "Separated", "S\u{e9}par\u{e9}"),
    ("contact.live.approaching", "Approaching", "En approche"),
    ("contact.live.almost", "Almost touching", "Presque en contact"),
    ("contact.live.contact", "Contact", "Contact"),
    ("contact.live.penetrating", "Penetrating", "P\u{e9}n\u{e8}tre"),
    ("contact.live.intersecting", "Intersecting", "Intersection"),
    ("contact.live.locked", "Locked to surface", "Verrouill\u{e9} \u{e0} la surface"),
];

/// Triangles drawn at most per part, so a huge mesh never costs a frame.
const MAX_TRIS: usize = 6000;
const BURIED: [f32; 4] = [1.0, 0.08, 0.05, 0.92];

pub fn color(state: ContactState, alpha: f32) -> [f32; 4] {
    let [r, g, b] = state.rgb().map(|c| f32::from(c) / 255.0);
    [r, g, b, alpha]
}

pub fn color32(state: ContactState) -> Color32 {
    let [r, g, b] = state.rgb();
    Color32::from_rgb(r, g, b)
}

fn f(p: DVec3) -> [f32; 3] {
    p.as_vec3().to_array()
}

/// Lifts a triangle a little toward the viewer: a fill on a surface never flickers against it.
fn lifted(view: &ViewInfo, t: &Tri) -> [[f32; 3]; 3] {
    t.map(|p| {
        let toward = if view.is_2d() { DVec3::ZERO } else { (view.cam3d.pos - p).normalize_or_zero() };
        f(p + toward * (pixel_world_size(view, p) * 1.5).clamp(0.01, 2.0))
    })
}

fn fill(out: &mut Overlay, view: &ViewInfo, tris: &[Tri], color: [f32; 4], through: f32) {
    for t in tris.iter().take(MAX_TRIS).filter(|t| t.iter().all(|p| p.is_finite())) {
        out.triangles.push(OverlayTri { p: lifted(view, t), color });
        if through > 0.0 {
            let c = [color[0], color[1], color[2], through];
            out.triangles_on_top.push(OverlayTri { p: t.map(f), color: c });
        }
    }
}

/// The outer edges of a set of triangles (edges used once).
fn border(tris: &[Tri]) -> Vec<[DVec3; 2]> {
    let key = |p: DVec3| (p * 256.0).round().as_i64vec3();
    let mut seen: std::collections::HashMap<_, (u32, [DVec3; 2])> = std::collections::HashMap::new();
    for t in tris.iter().take(MAX_TRIS) {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let (ka, kb) = (key(a).to_array(), key(b).to_array());
            if ka == kb {
                continue;
            }
            let id = if ka < kb { (ka, kb) } else { (kb, ka) };
            seen.entry(id).or_insert((0, [a, b])).0 += 1;
        }
    }
    let mut out: Vec<_> = seen.into_iter().filter(|(_, (n, _))| *n == 1).collect();
    out.sort_unstable_by_key(|(k, _)| *k);
    out.into_iter().map(|(_, (_, e))| e).collect()
}

fn dotted(out: &mut Overlay, view: &ViewInfo, a: DVec3, b: DVec3, color: [f32; 4]) {
    let n = ((b - a).length() / (pixel_world_size(view, a.midpoint(b)) * 5.0).max(1e-6)).clamp(2.0, 200.0) as usize;
    for i in (0..n).step_by(2) {
        let at = |k: usize| f(a.lerp(b, k as f64 / n as f64));
        out.lines_on_top.push(OverlayLine { a: at(i), b: at((i + 1).min(n)), color });
    }
}

fn draw_part(r: &LivePart, xray: bool, view: &ViewInfo, out: &mut Overlay) {
    if r.state != ContactState::Separated {
        fill(out, view, &r.receiver_faces, color(r.state, 0.22), 0.0);
        fill(out, view, &r.moving_faces, color(r.state, 0.38), 0.0);
    }
    if !r.patch.is_empty() {
        fill(out, view, &r.patch, color(r.state, 0.55), 0.28);
        for [a, b] in border(&r.patch) {
            thick_line_on_top(out, view, a, b, color(r.state, 1.0));
        }
    }
    if xray && r.state.overlaps() {
        for t in r.buried.iter().take(MAX_TRIS).filter(|t| t.iter().all(|p| p.is_finite())) {
            let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
            let shade = 0.62 + 0.38 * n.dot(DVec3::new(0.36, 0.48, 0.8)).abs() as f32;
            let c = [BURIED[0] * shade, BURIED[1] * shade, BURIED[2] * shade, BURIED[3]];
            out.triangles_on_top.push(OverlayTri { p: t.map(f), color: c });
        }
    }
    for [a, b] in r.crossing.iter().take(MAX_TRIS) {
        out.lines_on_top.push(OverlayLine { a: f(*a), b: f(*b), color: [1.0, 0.85, 0.8, 1.0] });
    }
}

pub fn draw_report(r: &LiveReport, xray: bool, view: &ViewInfo, out: &mut Overlay) {
    if r.distance.is_none() {
        return;
    }
    for part in &r.parts {
        draw_part(part, xray, view, out);
    }
    let c = color(r.state, 1.0);
    if (r.on_moving - r.on_receiver).length_squared() > 1e-8 {
        thick_line_on_top(out, view, r.on_moving, r.on_receiver, c);
        out.points.push(OverlayPoint { pos: f(r.on_receiver), color: c, size_px: 7.0 });
    }
    out.points.push(OverlayPoint { pos: f(r.on_moving), color: [1.0; 4], size_px: 9.0 });
    out.points.push(OverlayPoint { pos: f(r.on_moving), color: c, size_px: 6.0 });
    if let Some(l) = &r.landing {
        let state = if l.obstructed { ContactState::Intersecting } else { ContactState::Contact };
        fill(out, view, &l.footprint, color(state, 0.3), 0.08);
        for [a, b] in &l.outline {
            out.lines_on_top.push(OverlayLine { a: f(*a), b: f(*b), color: color(state, 0.9) });
        }
        for [a, b] in &l.links {
            dotted(out, view, *a, *b, color(state, 0.8));
        }
    }
}

pub fn label(r: &LiveReport) -> Option<String> {
    let d = r.distance?;
    Some(format!("{} {}  {}", r.state.symbol(), distance_text(d), t!(r.state.label_key())))
}

/// The numbers: beside the cursor during a drag, beside the contact otherwise.
pub fn paint_report(state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
    let shared = state.runtime.contact_live.lock();
    let Some(r) = shared.report.as_ref() else { return };
    if let Some(l) = &r.landing
        && let Some([a, b]) = l.links.first()
        && let Some(at) = view.world_to_screen(a.midpoint(*b)).filter(|p| view.rect.contains(*p))
    {
        let state = if l.obstructed { ContactState::Intersecting } else { ContactState::Contact };
        paint::text_pill(painter, at, Align2::LEFT_CENTER, distance_text(l.distance), color32(state));
    }
    if !state.settings.placement.contact.cursor_distance {
        return;
    }
    let Some(text) = label(r) else { return };
    let pointer = painter.ctx().input(|i| i.pointer.latest_pos()).filter(|p| view.rect.contains(*p));
    if let Some(p) = pointer.filter(|_| state.runtime.selection.drag.is_some()) {
        paint::text_pill(painter, p + vec2(24.0, -14.0), Align2::LEFT_BOTTOM, text, color32(r.state));
    } else if state.runtime.selection.drag.is_none()
        && !view.is_2d()
        && let Some(p) = view.world_to_screen(r.on_receiver).filter(|p| view.rect.contains(*p))
    {
        paint::text_pill(painter, p + vec2(14.0, 10.0), Align2::LEFT_TOP, text, color32(r.state));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Rect, pos2};
    use hp_app::view::{Camera2d, Camera3d, ViewKind};

    fn view() -> ViewInfo {
        ViewInfo {
            index: 0,
            kind: ViewKind::Perspective,
            rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0)),
            cam3d: Camera3d::default(),
            cam2d: Camera2d::default(),
            pixels_per_point: 1.0,
            grid: 16.0,
        }
    }

    fn quad(z: f64) -> Vec<Tri> {
        let p = |x: f64, y: f64| DVec3::new(x, y, z);
        vec![[p(0.0, 0.0), p(8.0, 0.0), p(8.0, 8.0)], [p(0.0, 0.0), p(8.0, 8.0), p(0.0, 8.0)]]
    }

    #[test]
    fn the_border_of_a_quad_has_no_diagonal() {
        assert_eq!(border(&quad(0.0)).len(), 4);
    }

    #[test]
    fn colours_come_with_a_number_and_a_word() {
        let mut r = LiveReport { distance: Some(1.25), state: ContactState::Approaching, ..Default::default() };
        assert!(label(&r).is_some_and(|l| l.contains("+1.250 HU")));
        r.distance = None;
        assert_eq!(label(&r), None);
        let mut out = Overlay::default();
        draw_report(&r, true, &view(), &mut out);
        assert!(out.is_empty(), "nothing near: nothing drawn");
    }

    #[test]
    fn the_buried_part_is_drawn_only_while_it_overlaps_and_xray_is_on() {
        let r = |state| LiveReport {
            distance: Some(-1.0),
            state,
            parts: vec![LivePart { state, buried: quad(0.0), ..Default::default() }],
            ..Default::default()
        };
        let count = |state, xray| {
            let mut out = Overlay::default();
            draw_report(&r(state), xray, &view(), &mut out);
            out.triangles_on_top.len()
        };
        assert_eq!(count(ContactState::Intersecting, true), 2);
        assert_eq!(count(ContactState::Intersecting, false), 0);
        assert_eq!(count(ContactState::Contact, true), 0);
    }
}
