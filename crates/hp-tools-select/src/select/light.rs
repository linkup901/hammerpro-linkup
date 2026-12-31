//! CSEET: the light origin circle of the select tool. What it does to the map is in `hp_app::runtime::light_origin`.

use egui::{Align2, FontId, Painter, Stroke, vec2};
use glam::DVec3;
use hp_app::runtime::light_origin::{self, COLOR, TEXT_COLOR};
use hp_app::{AppState, Severity, ViewInfo};
use hp_editor::{EditError, Id};

use crate::handles::{HelperHandle, HelperKind, LIGHT_RADIUS};
use crate::screen::{dashed_segment, view_clip};

/// Lines drawn to the circle when many props share it.
const MAX_LINES: usize = 64;

pub(super) fn handle(state: &AppState) -> Option<(Id, HelperHandle)> {
    let p = light_origin::active(state)?;
    let (id, _) = *p.props.first()?;
    let key = light_origin::KEY.to_owned();
    Some((id, HelperHandle { key, index: 0, kind: HelperKind::LightOrigin, pos: p.pos }))
}

pub(super) fn finish(state: &mut AppState, pos: DVec3) -> Result<(), EditError> {
    let Some(point) = light_origin::find(state) else { return Ok(()) };
    let AppState { doc, assets, .. } = state;
    let Some(fgd) = assets.fgd() else { return Ok(()) };
    let moved = light_origin::apply(doc, fgd, &point, pos)?;
    if let Some(text) = light_origin::moved_text(&moved) {
        state.notify(Severity::Info, text);
    }
    Ok(())
}

pub(super) fn paint(state: &AppState, view: &ViewInfo, painter: &Painter, pos: DVec3, hovered: bool) {
    let (Some(point), Some(s)) = (light_origin::active(state), view.world_to_screen(pos)) else { return };
    let clip = view_clip(view.rect);
    let mut lines = Vec::new();
    for c in point.centers.iter().take(MAX_LINES) {
        if let Some(a) = view.world_to_screen(*c) {
            dashed_segment(&mut lines, a, s, clip, Stroke::new(1.5, COLOR), 5.0, 4.0);
        }
    }
    painter.extend(lines);
    if !clip.contains(s) {
        return;
    }
    let r = if hovered { LIGHT_RADIUS + 1.5 } else { LIGHT_RADIUS };
    painter.circle(s, r, COLOR.gamma_multiply(0.27), Stroke::new(2.5, COLOR));
    if let Some(name) = &point.name {
        // Above the name that the 2D views may draw next to the entity.
        painter.text(s + vec2(12.0, -15.0), Align2::LEFT_CENTER, name, FontId::proportional(12.0), TEXT_COLOR);
    }
}
