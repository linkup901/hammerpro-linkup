//! CSEET: the 3D skybox alignment overlay (Map > Sky alignment, View > Show / hide): the map's edge coloured by
//! how well the 3D skybox continues it, the step as a bar with its size, hatching where the sky has no ground, and
//! marks on floating, sunk and misplaced sky props. Drawn at the world positions, so it fits both the normal view
//! and "3D skybox in place". Every colour comes with a shape or a number (Okabe-Ito colours, safe for colour-blind
//! eyes). Sky ground that lies lower under the map itself is how it must be and is not drawn.

use std::cell::RefCell;

use egui::{Align2, Color32, Pos2, Rect, pos2, vec2};
use glam::DVec3;
use hp_app::view::{ViewInfo, ViewKind};
use hp_app::{AppState, sky_view, t};
use hp_editor::sky_align::{EdgeSample, EdgeStatus, Finding, FindingKind, SkyAlignReport};
use hp_render::{Overlay, OverlayLine, OverlayTri};

use super::OverlayLayer;
use crate::paint::{PILL_BG, TEXT, overlay_color, small_font};

pub(crate) fn layers() -> Vec<Box<dyn OverlayLayer>> {
    vec![Box::new(SkyAlignLayer::default())]
}

pub const FITS: [f32; 4] = [0.0, 0.78, 0.56, 1.0];
pub const SMALL_STEP: [f32; 4] = [0.95, 0.90, 0.26, 1.0];
pub const STEP: [f32; 4] = [0.95, 0.38, 0.05, 1.0];
pub const NO_SKY: [f32; 4] = [0.93, 0.50, 0.78, 1.0];
pub const FLOATING: [f32; 4] = [0.95, 0.65, 0.05, 1.0];
pub const SUNK: [f32; 4] = [0.40, 0.75, 1.0, 1.0];
const CHOSEN: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const PREVIEW: [f32; 4] = [0.3, 1.0, 0.45, 1.0];
/// A step up to this many tolerances is "small".
const SMALL: f64 = 4.0;
/// How strongly the lines show through what stands in front of them.
const THROUGH: f32 = 0.30;
const MAX_LABELS: usize = 40;
const LABEL_REACH: f64 = 12_000.0;
const MAX_MARKS: usize = 4096;
/// A bar is drawn no higher than this (the number still says the whole step).
const MAX_BAR: f64 = 1536.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeClass {
    Fits,
    Small,
    Big,
    NoSky,
    Closed,
}

impl EdgeClass {
    pub fn of(s: &EdgeSample, tolerance: f64) -> Self {
        match s.status {
            EdgeStatus::Ok => EdgeClass::Fits,
            EdgeStatus::Closed => EdgeClass::Closed,
            EdgeStatus::Gap | EdgeStatus::NoSky => EdgeClass::NoSky,
            EdgeStatus::StepUp | EdgeStatus::StepDown => {
                if s.delta.unwrap_or(0.0).abs() <= tolerance * SMALL { EdgeClass::Small } else { EdgeClass::Big }
            }
        }
    }

    pub fn color(self) -> [f32; 4] {
        match self {
            EdgeClass::Fits => FITS,
            EdgeClass::Small => SMALL_STEP,
            EdgeClass::Big => STEP,
            EdgeClass::NoSky => NO_SKY,
            EdgeClass::Closed => [0.6, 0.6, 0.6, 0.6],
        }
    }
}

struct Label {
    pos: DVec3,
    text: String,
    color: Color32,
}

/// Collects lines for the 3D view (hidden parts shine through faintly) or a 2D view.
struct Pen<'a> {
    out: &'a mut Overlay,
    flat: bool,
    /// World units per pixel of a 2D view.
    px: f64,
}

impl Pen<'_> {
    fn line(&mut self, a: DVec3, b: DVec3, color: [f32; 4]) {
        if !a.is_finite() || !b.is_finite() {
            return;
        }
        let (a, b) = (a.as_vec3().to_array(), b.as_vec3().to_array());
        if self.flat {
            self.out.lines_on_top.push(OverlayLine { a, b, color });
        } else {
            self.out.lines.push(OverlayLine { a, b, color });
            let faint = [color[0], color[1], color[2], color[3] * THROUGH];
            self.out.lines_on_top.push(OverlayLine { a, b, color: faint });
        }
    }

    /// A line three (2D: five) lines thick.
    fn thick(&mut self, a: DVec3, b: DVec3, color: [f32; 4]) {
        let along = (b - a).normalize_or_zero();
        let side = along.cross(DVec3::Z).normalize_or(DVec3::X);
        let steps: &[f64] = if self.flat { &[-2.0, -1.0, 0.0, 1.0, 2.0] } else { &[-1.0, 0.0, 1.0] };
        let w = if self.flat { self.px } else { 1.5 };
        for s in steps {
            let o = if self.flat { side * (s * w) } else { DVec3::Z * (s * w) };
            self.line(a + o, b + o, color);
        }
    }

    fn quad(&mut self, q: [DVec3; 4], color: [f32; 4]) {
        if self.flat || q.iter().any(|p| !p.is_finite()) {
            return;
        }
        let q = q.map(|p| p.as_vec3().to_array());
        for p in [[q[0], q[1], q[2]], [q[0], q[2], q[3]], [q[2], q[1], q[0]], [q[3], q[2], q[0]]] {
            self.out.triangles.push(OverlayTri { p, color });
        }
    }
}

/// The part of the edge each sample stands for: half way to its neighbours.
fn spans(samples: &[EdgeSample], step: f64) -> Vec<(DVec3, DVec3)> {
    let reach = step.max(16.0) * 2.0;
    let mid = |i: usize, j: Option<usize>, back: f64| {
        let s = &samples[i];
        match j.and_then(|j| samples.get(j)).filter(|n| n.world_pos.distance(s.world_pos) <= reach) {
            Some(n) => (s.world_pos + n.world_pos) * 0.5,
            None => {
                let along = DVec3::Z.cross(s.outward).normalize_or_zero();
                let ahead = samples.get(i + 1).filter(|n| n.world_pos.distance(s.world_pos) <= reach);
                let behind = i.checked_sub(1).map(|k| &samples[k]).filter(|n| n.world_pos.distance(s.world_pos) <= reach);
                let dir = match (behind, ahead) {
                    (_, Some(n)) => (n.world_pos - s.world_pos).normalize_or(along),
                    (Some(n), None) => (s.world_pos - n.world_pos).normalize_or(along),
                    (None, None) => along,
                };
                s.world_pos + dir * (back * step * 0.5)
            }
        }
    };
    (0..samples.len()).map(|i| (mid(i, i.checked_sub(1), -1.0), mid(i, Some(i + 1), 1.0))).collect()
}

fn edge(pen: &mut Pen<'_>, r: &SkyAlignReport, tolerance: f64) {
    let lift = DVec3::Z * 3.0;
    for ((a, b), s) in spans(&r.samples, r.stats.edge_step).into_iter().zip(&r.samples) {
        let class = EdgeClass::of(s, tolerance);
        let color = class.color();
        let out = DVec3::new(s.outward.x, s.outward.y, 0.0).normalize_or_zero();
        let (a, b) = (a + lift, b + lift);
        match class {
            EdgeClass::Closed => pen.line(a, b, color),
            EdgeClass::Fits => pen.thick(a, b, color),
            EdgeClass::NoSky => {
                // Dashes, and a cross-bar on a post in 3D.
                for k in 0..2 {
                    let t = |x: f64| a.lerp(b, x);
                    pen.thick(t(f64::from(k) * 0.5 + 0.05), t(f64::from(k) * 0.5 + 0.3), color);
                }
                let p = s.world_pos + lift;
                if pen.flat {
                    let l = out * (pen.px * 12.0);
                    pen.line(p, p + l, color);
                } else {
                    let half = (b - a).normalize_or_zero() * 14.0;
                    pen.line(p, p + DVec3::Z * 72.0, color);
                    pen.line(p + DVec3::Z * 58.0 - half, p + DVec3::Z * 86.0 + half, color);
                    pen.line(p + DVec3::Z * 86.0 - half, p + DVec3::Z * 58.0 + half, color);
                }
            }
            EdgeClass::Small | EdgeClass::Big => {
                pen.thick(a, b, color);
                let d = s.delta.unwrap_or(0.0).clamp(-MAX_BAR, MAX_BAR);
                let p = s.world_pos;
                if pen.flat {
                    let l = if class == EdgeClass::Big { 14.0 } else { 7.0 } * pen.px;
                    pen.thick(p, p + out * l, color);
                    continue;
                }
                pen.quad([a, b, b + DVec3::Z * d, a + DVec3::Z * d], [color[0], color[1], color[2], 0.30]);
                pen.thick(a + DVec3::Z * d, b + DVec3::Z * d, color);
                // The bar stands a little inside the edge, in front of the step.
                let q = p - out * 4.0;
                let side = (b - a).normalize_or_zero();
                for o in [-1.5, 0.0, 1.5] {
                    pen.line(q + side * o, q + side * o + DVec3::Z * d, color);
                }
                let cap = side * 12.0;
                pen.line(q + DVec3::Z * d - cap, q + DVec3::Z * d + cap, color);
            }
        }
    }
}

/// Outline and diagonal hatching of a box seen from above, at the height of the finding.
fn hatch(pen: &mut Pen<'_>, f: &Finding, color: [f32; 4]) {
    let (lo, hi, z) = (f.extent.min, f.extent.max, f.world_pos.z);
    if !lo.is_finite() || !hi.is_finite() || hi.x <= lo.x || hi.y <= lo.y {
        return;
    }
    let p = |x: f64, y: f64| DVec3::new(x, y, z);
    let c = [p(lo.x, lo.y), p(hi.x, lo.y), p(hi.x, hi.y), p(lo.x, hi.y)];
    for i in 0..4 {
        pen.thick(c[i], c[(i + 1) % 4], color);
    }
    let (w, h) = (hi.x - lo.x, hi.y - lo.y);
    let gap = ((w + h) / 24.0).max(48.0);
    let mut k = gap;
    while k < w + h {
        // x + y = k inside the box.
        let a = if k <= w { p(lo.x + k, lo.y) } else { p(hi.x, lo.y + k - w) };
        let b = if k <= h { p(lo.x, lo.y + k) } else { p(lo.x + k - h, hi.y) };
        pen.line(a, b, color);
        k += gap;
    }
}

fn outline_box(pen: &mut Pen<'_>, lo: DVec3, hi: DVec3, color: [f32; 4]) {
    let c = |i: usize| {
        DVec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        )
    };
    for (a, b) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
        pen.line(c(a), c(b), color);
    }
}

fn cross(pen: &mut Pen<'_>, at: DVec3, color: [f32; 4]) {
    let s = if pen.flat { pen.px * 6.0 } else { 48.0 };
    let up = if pen.flat { DVec3::Y } else { DVec3::Z };
    pen.thick(at - DVec3::X * s - up * s, at + DVec3::X * s + up * s, color);
    pen.thick(at - DVec3::X * s + up * s, at + DVec3::X * s - up * s, color);
}

/// A triangle pointing up or down: in a 2D view a symbol of fixed size, in 3D an arrow head at the prop's base.
fn arrow(pen: &mut Pen<'_>, at: DVec3, size: f64, up: bool, color: [f32; 4]) {
    let k = if up { 1.0 } else { -1.0 };
    if pen.flat {
        let s = pen.px * 6.0;
        let c = [
            at + DVec3::new(0.0, s * k, 0.0),
            at + DVec3::new(-s, -s * 0.8 * k, 0.0),
            at + DVec3::new(s, -s * 0.8 * k, 0.0),
        ];
        for i in 0..3 {
            pen.thick(c[i], c[(i + 1) % 3], color);
        }
        return;
    }
    let base = at - DVec3::Z * (size * k);
    for side in [DVec3::X, DVec3::Y] {
        pen.line(at, base + side * (size * 0.6), color);
        pen.line(at, base - side * (size * 0.6), color);
        pen.line(base + side * (size * 0.6), base - side * (size * 0.6), color);
    }
}

fn marks(pen: &mut Pen<'_>, r: &SkyAlignReport) {
    for f in r.findings.iter().take(MAX_MARKS) {
        let (lo, hi) = (f.extent.min, f.extent.max);
        match f.kind {
            FindingKind::Gap | FindingKind::HoleInSky => hatch(pen, f, NO_SKY),
            FindingKind::SkyAboveWorld | FindingKind::SkyInFrontOfMap => hatch(pen, f, STEP),
            // Often as large as the map: a cross here, the whole box only for the chosen one.
            FindingKind::SkyCliff | FindingKind::UnsewnSkySeam => cross(pen, f.world_pos, STEP),
            FindingKind::FloatingSkyProp => {
                let ground = f.world_pos - DVec3::Z * f.value.abs().min(MAX_BAR);
                let s = (f.value.abs() * 0.4).clamp(12.0, 96.0);
                arrow(pen, f.world_pos, s, true, FLOATING);
                if !pen.flat {
                    pen.thick(ground, f.world_pos, FLOATING);
                    pen.line(ground - DVec3::X * s, ground + DVec3::X * s, FLOATING);
                    pen.line(ground - DVec3::Y * s, ground + DVec3::Y * s, FLOATING);
                }
            }
            FindingKind::SunkSkyProp => {
                let ground = f.world_pos + DVec3::Z * f.value.abs().min(MAX_BAR);
                let s = (f.value.abs() * 0.4).clamp(12.0, 96.0);
                arrow(pen, if pen.flat { f.world_pos } else { ground }, s, false, SUNK);
                if !pen.flat {
                    pen.thick(ground, f.world_pos, SUNK);
                }
            }
            FindingKind::SkyPropInsideMap | FindingKind::MisplacedSkyProp => outline_box(pen, lo, hi, NO_SKY),
            FindingKind::SkyBelowHorizon => cross(pen, f.world_pos, NO_SKY),
            FindingKind::WaterBreak => outline_box(pen, lo, hi, SUNK),
            FindingKind::StepUp | FindingKind::StepDown => {}
            FindingKind::WrongScaleOrCamera | FindingKind::OutsideRoom => {}
        }
    }
}

/// Everything but the numbers. `px`: world units per pixel of a 2D view, None for the 3D view.
pub fn draw(state: &AppState, px: Option<f64>, out: &mut Overlay) {
    if !sky_view::overlay_on(state) {
        return;
    }
    let rt = &state.runtime.sky_align;
    let Some(report) = &rt.report else { return };
    let mut pen = Pen { out, flat: px.is_some(), px: px.unwrap_or(1.0) };
    edge(&mut pen, report, state.settings.sky_align.tolerance());
    marks(&mut pen, report);
    if let Some(f) = rt.selected.and_then(|i| report.findings.get(i)) {
        let grow = DVec3::splat(if pen.flat { pen.px * 4.0 } else { 6.0 });
        outline_box(&mut pen, f.extent.min - grow, f.extent.max + grow, CHOSEN);
    }
    if let Some(p) = rt.preview.as_ref().filter(|p| p.shown.is_none()) {
        for [a, b] in &p.plan.preview {
            pen.thick(report.space.to_world(*a), report.space.to_world(*b), PREVIEW);
        }
    }
}

/// What the MCP tool `screenshot_view` draws of it (without the numbers).
pub fn screenshot_overlay(state: &AppState, kind: ViewKind, zoom: f64, out: &mut Overlay) {
    match kind {
        ViewKind::Perspective => draw(state, None, out),
        ViewKind::Top => draw(state, Some(1.0 / zoom.max(1e-6)), out),
        _ => {}
    }
}

/// The step in units with its direction, at the worst sample of each stretch.
fn labels(r: &SkyAlignReport, tolerance: f64) -> Vec<Label> {
    const STRETCH: f64 = 1024.0;
    let mut out: Vec<Label> = Vec::new();
    let mut run: Vec<&EdgeSample> = Vec::new();
    let mut flush = |run: &mut Vec<&EdgeSample>| {
        let Some(worst) = run.iter().max_by(|a, b| a.delta.unwrap_or(0.0).abs().total_cmp(&b.delta.unwrap_or(0.0).abs()))
        else {
            return;
        };
        let class = EdgeClass::of(worst, tolerance);
        let color = overlay_color(class.color());
        match (class, worst.delta) {
            (EdgeClass::NoSky, _) => {
                let mid = run[run.len() / 2];
                out.push(Label { pos: mid.world_pos + DVec3::Z * 96.0, text: t!("skyalign.legend.no_ground").to_owned(), color });
            }
            (EdgeClass::Small | EdgeClass::Big, Some(d)) => {
                let sign = if d > 0.0 { "\u{25B2} +" } else { "\u{25BC} -" };
                out.push(Label { pos: worst.world_pos + DVec3::Z * d.max(24.0), text: format!("{sign}{}", sky_view::units(d)), color });
            }
            _ => {}
        }
        run.clear();
    };
    for s in &r.samples {
        let same = run.last().is_none_or(|l: &&EdgeSample| {
            l.status == s.status && l.world_pos.distance(s.world_pos) <= r.stats.edge_step.max(16.0) * 2.0
        });
        if !same || run.first().is_some_and(|f| f.world_pos.distance(s.world_pos) > STRETCH) {
            flush(&mut run);
        }
        run.push(s);
    }
    flush(&mut run);
    let marks = r.findings.iter().filter(|f| matches!(f.kind, FindingKind::FloatingSkyProp | FindingKind::SunkSkyProp));
    for f in marks.take(MAX_MARKS) {
        let up = f.kind == FindingKind::FloatingSkyProp;
        let (sign, color) = if up { ("\u{25B2}", FLOATING) } else { ("\u{25BC}", SUNK) };
        out.push(Label {
            pos: f.world_pos,
            text: format!("{sign} {}", sky_view::units(f.value)),
            color: overlay_color(color),
        });
    }
    out
}

type LabelKey = (u64, u64, hp_app::i18n::Lang);

#[derive(Default)]
struct SkyAlignLayer {
    labels: RefCell<Option<(LabelKey, Vec<Label>)>>,
}

fn legend(painter: &egui::Painter, corner: Pos2) {
    let rows = [
        (FITS, "\u{2500}", t!("skyalign.legend.ok")),
        (SMALL_STEP, "\u{2502}", t!("skyalign.legend.small")),
        (STEP, "\u{2503}", t!("skyalign.legend.step")),
        (NO_SKY, "\u{00D7}", t!("skyalign.legend.none")),
        (FLOATING, "\u{25B2}", t!("skyalign.legend.floating")),
        (SUNK, "\u{25BC}", t!("skyalign.legend.sunk")),
    ];
    let texts: Vec<_> = rows.iter().map(|(_, _, s)| painter.layout_no_wrap((*s).to_owned(), small_font(), TEXT)).collect();
    let line = 15.0;
    let width = texts.iter().map(|g| g.size().x).fold(0.0, f32::max) + 32.0;
    let rect = Align2::RIGHT_BOTTOM.anchor_size(corner, vec2(width, line * rows.len() as f32 + 6.0));
    painter.rect_filled(rect, 4, PILL_BG);
    for (i, ((color, mark, _), text)) in rows.iter().zip(texts).enumerate() {
        let y = rect.top() + 3.0 + line * i as f32;
        painter.text(pos2(rect.left() + 13.0, y + line * 0.5), Align2::CENTER_CENTER, *mark, small_font(), overlay_color(*color));
        painter.galley(pos2(rect.left() + 26.0, y), text, TEXT);
    }
}

impl OverlayLayer for SkyAlignLayer {
    fn name(&self) -> &'static str {
        "sky_align"
    }

    fn retained_version(&self, state: &AppState, view: &ViewInfo) -> Option<u64> {
        if !matches!(view.kind, ViewKind::Perspective | ViewKind::Top) || !sky_view::overlay_on(state) {
            return None;
        }
        let rt = &state.runtime.sky_align;
        rt.report.as_ref()?;
        // Lines of a 2D view keep their width in pixels: drawn again when the zoom changes.
        let zoom = if view.is_2d() { (view.cam2d.zoom * f64::from(view.pixels_per_point)).to_bits() } else { 0 };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&(rt.version, zoom, state.settings.sky_align.tolerance().to_bits()), &mut h);
        Some(std::hash::Hasher::finish(&h))
    }

    fn retained(&self, state: &AppState, view: &ViewInfo, out: &mut Overlay) {
        let px = view.is_2d().then(|| 1.0 / (view.cam2d.zoom * f64::from(view.pixels_per_point)).max(1e-6));
        draw(state, px, out);
    }

    fn paint(&self, state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
        if !matches!(view.kind, ViewKind::Perspective | ViewKind::Top) || !sky_view::overlay_on(state) {
            return;
        }
        let rt = &state.runtime.sky_align;
        let Some(report) = &rt.report else { return };
        let tolerance = state.settings.sky_align.tolerance();
        let key = (rt.version, tolerance.to_bits(), hp_app::i18n::lang());
        let mut cache = self.labels.borrow_mut();
        if cache.as_ref().is_none_or(|(k, _)| *k != key) {
            *cache = Some((key, labels(report, tolerance)));
        }
        let Some((_, list)) = cache.as_ref() else { return };
        let mut taken: Vec<Rect> = Vec::new();
        let mut put = |pos: Pos2, text: &str, color: Color32, always: bool| {
            let galley = painter.layout_no_wrap(text.to_owned(), small_font(), color);
            let rect = Align2::CENTER_BOTTOM.anchor_size(pos - vec2(0.0, 4.0), galley.size() + vec2(8.0, 2.0));
            if !always && taken.iter().any(|r| r.intersects(rect)) {
                return;
            }
            painter.rect_filled(rect, 4, PILL_BG);
            painter.galley(rect.min + vec2(4.0, 1.0), galley, color);
            taken.push(rect.expand(2.0));
        };
        let inside = view.rect.shrink(8.0);
        if let Some(f) = rt.selected.and_then(|i| report.findings.get(i))
            && let Some(p) = view.world_to_screen(f.world_pos + DVec3::Z * 24.0).filter(|p| inside.contains(*p))
        {
            put(p, &sky_view::describe(state, f), Color32::WHITE, true);
        }
        let mut near: Vec<(f64, Pos2, &Label)> = list
            .iter()
            .filter_map(|l| {
                let d = if view.is_2d() { 0.0 } else { l.pos.distance(view.cam3d.pos) };
                if d > LABEL_REACH {
                    return None;
                }
                view.world_to_screen(l.pos).filter(|p| inside.contains(*p)).map(|p| (d, p, l))
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, p, l) in near.into_iter().take(MAX_LABELS) {
            put(p, &l.text, l.color, false);
        }
        if !view.is_2d() && state.ui.show_sky_align && !state.settings.render.disp_walkable {
            legend(painter, view.rect.right_bottom() + vec2(-6.0, -6.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use hp_editor::sky_align::{FindingSeverity, SkyAlignStats, SkySpace};

    use super::*;

    fn sample(x: f64, delta: Option<f64>, status: EdgeStatus) -> EdgeSample {
        EdgeSample {
            world_pos: DVec3::new(x, 0.0, 0.0),
            outward: DVec3::Y,
            world_z: Some(0.0),
            sky_z: delta,
            delta,
            status,
            visible: true,
        }
    }

    fn report() -> SkyAlignReport {
        let mut samples: Vec<EdgeSample> = (0..4).map(|i| sample(f64::from(i) * 128.0, Some(3.0), EdgeStatus::Ok)).collect();
        samples.extend((4..8).map(|i| sample(f64::from(i) * 128.0, Some(200.0 + f64::from(i)), EdgeStatus::StepUp)));
        samples.extend((8..12).map(|i| sample(f64::from(i) * 128.0, None, EdgeStatus::NoSky)));
        samples.extend((12..14).map(|i| sample(f64::from(i) * 128.0, Some(-30.0), EdgeStatus::StepDown)));
        samples.extend((14..16).map(|i| sample(f64::from(i) * 128.0, None, EdgeStatus::Closed)));
        let finding = |kind, x: f64, value| Finding {
            kind,
            severity: FindingSeverity::High,
            world_pos: DVec3::new(x, 600.0, 0.0),
            sky_pos: DVec3::ZERO,
            extent: hp_geom::Aabb::new(DVec3::new(x - 256.0, 344.0, -8.0), DVec3::new(x + 256.0, 856.0, 8.0)),
            value,
            objects: Vec::new(),
            notes: Vec::new(),
        };
        SkyAlignReport {
            camera: 1,
            space: SkySpace { camera: DVec3::ZERO, scale: 16.0 },
            room: None,
            footprint: Vec::new(),
            samples,
            findings: vec![finding(FindingKind::HoleInSky, 0.0, 1.0), finding(FindingKind::FloatingSkyProp, 800.0, 90.0)],
            stats: SkyAlignStats { edge_step: 128.0, ..Default::default() },
        }
    }

    #[test]
    fn every_class_has_its_own_colour_and_label() {
        let r = report();
        let class = |i: usize| EdgeClass::of(&r.samples[i], 16.0);
        assert_eq!(
            [class(0), class(4), class(8), class(12), class(14)],
            [EdgeClass::Fits, EdgeClass::Big, EdgeClass::NoSky, EdgeClass::Small, EdgeClass::Closed]
        );
        hp_app::register_translations();
        let texts: Vec<String> =
            hp_app::i18n::with_lang(hp_app::i18n::Lang::En, || labels(&r, 16.0).into_iter().map(|l| l.text).collect());
        assert_eq!(texts, ["\u{25B2} +207", "no ground", "\u{25BC} -30", "\u{25B2} 90"], "one number per stretch, the worst");
    }

    #[test]
    fn the_edge_is_one_unbroken_line() {
        let r = report();
        let s = spans(&r.samples, 128.0);
        for w in s.windows(2) {
            assert!(w[0].1.distance(w[1].0) < 1e-9, "{w:?}");
        }
        assert!((s[0].0.x + 64.0).abs() < 1e-9, "the ends reach half a step out: {:?}", s[0]);
    }

    #[test]
    fn it_draws_only_while_it_is_on() {
        let mut state = hp_app::testing::test_state();
        state.runtime.sky_align.report = Some(std::sync::Arc::new(report()));
        let mut out = Overlay::default();
        draw(&state, None, &mut out);
        assert!(out.is_empty(), "off by default");
        state.settings.sky_align.overlay = true;
        draw(&state, None, &mut out);
        assert!(!out.lines.is_empty() && !out.triangles.is_empty());
        let mut top = Overlay::default();
        draw(&state, Some(4.0), &mut top);
        assert!(top.lines.is_empty() && top.triangles.is_empty() && !top.lines_on_top.is_empty());
        state.runtime.lab.player.active = true;
        let mut player = Overlay::default();
        draw(&state, None, &mut player);
        assert!(player.is_empty(), "the player view stays clean");
        state.runtime.lab.player.active = false;
        state.settings.sky_align.overlay = false;
        state.ui.show_sky_align = true;
        draw(&state, None, &mut player);
        assert!(!player.is_empty(), "on while the window is open");
    }
}
