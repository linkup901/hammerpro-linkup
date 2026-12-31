//! CSEET: stable widget ids. A widget records its screen rectangle each frame under one of these ids, and the
//! guided tour spotlights it. The ids are a contract shared with other branches (cseet-layout uses the same
//! ones for its Hammer / Hammer++ layout presets): add ids, never rename one.

use egui::{Context, Id, Rect};

pub const VIEWPORTS: &str = "viewports";
pub const TOOLBAR: &str = "toolbar";
pub const TOOL_PALETTE: &str = "tool_palette";
pub const STATUS_BAR: &str = "status_bar";
/// Menu bar titles use their category label key: menu.file, menu.edit, menu.view, menu.map, menu.tools,
/// menu.window, menu.help.
pub const MENU_PREFIX: &str = "menu.";
pub const OVERLAYS_PANEL: &str = "overlays.panel";
pub const OVERLAYS_HAMMERPP_DEFAULTS: &str = "overlays.hammerpp_defaults";
/// Placeholder for cseet-layout's "Show only Hammer++ features" toggle.
pub const OVERLAYS_HAMMERPP_ONLY: &str = "overlays.hammerpp_only";
pub const OVERLAYS_NO_HINTS: &str = "overlays.no_hints";
/// Reserved for cseet-layout: the layout preset picker.
pub const LAYOUT_PRESETS: &str = "layout.presets";
/// cseet-layout: Settings > Interface "Show only Hammer++ features" checkbox.
pub const LAYOUT_HAMMERPP_ONLY: &str = "layout.hammerpp_only";
/// cseet-layout: "Reset layout to preset" button.
pub const LAYOUT_RESET: &str = "layout.reset";
/// cseet-layout: the "More tools" button under the tool palette (only while extras are folded).
pub const LAYOUT_PALETTE_EXTRAS: &str = "layout.palette_extras";
/// cseet-layout: Tools > CSEET extras submenu (only while menus are folded).
pub const LAYOUT_MENU_EXTRAS: &str = "layout.menu_extras";
/// The Beginner / Hammer++ / Advanced switch at the right of the menu bar.
pub const LAYOUT_LEVEL: &str = "layout.level";
/// cseet-layout: each extras group checkbox records under its group id (hp_app::layout::collapsible_groups()).

/// CSEET: the "Repeat instead of scale" choice in the selection tool's Transform menu.
pub const SELTOOL_REPEAT: &str = "seltool.repeat";

#[derive(Clone, Copy, Debug)]
struct Mark {
    rect: Rect,
    frame: u64,
}

fn key(id: &str) -> Id {
    Id::unique(("cseet_anchor", id))
}

/// Record where a widget is this frame.
pub fn record(ctx: &Context, id: &str, rect: Rect) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| d.insert_temp(key(id), Mark { rect, frame }));
}

/// Where the widget was drawn in this or the previous frame; `None` when it is not on screen.
pub fn lookup(ctx: &Context, id: &str) -> Option<Rect> {
    let now = ctx.cumulative_frame_nr();
    let m: Mark = ctx.data(|d| d.get_temp(key(id)))?;
    (now.saturating_sub(m.frame) <= 1 && m.rect.is_positive()).then_some(m.rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_expire_when_not_drawn() {
        let ctx = Context::default();
        let r = Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(50.0, 20.0));
        ctx.run_ui(Default::default(), |ui| record(ui.ctx(), TOOLBAR, r)).textures_delta.clear();
        assert_eq!(lookup(&ctx, TOOLBAR), Some(r));
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        assert_eq!(lookup(&ctx, TOOLBAR), None);
        assert_eq!(lookup(&ctx, "nothing"), None);
    }
}
