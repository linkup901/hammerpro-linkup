//! CSEET: GUI layout presets (Hammer Pro, classic Hammer, Hammer++), the
//! "Show only Hammer++ features" switch and the collapsible extras groups.
//!
//! Stable widget ids for the in-editor tutorial (branch cseet-tour):
//! - settings page id `interface` (Settings > Interface)
//! - `hp_extras/<group id>` for each group checkbox, see `collapsible_groups()`
//! - `hp_extras/palette_button` (the "More tools" button of the tool palette)
//! - `hp_extras/menu` (Tools > CSEET extras)
//! - `hp_layout/preset/<preset id>` and `hp_layout/hammerpp_only`, `hp_layout/reset`

use egui::{RichText, Ui};
use hp_app::extend::{SettingsPage, page_order};
use hp_app::i18n::TrTable;
use hp_app::layout::{ExtraGroup, GroupPlace, LayoutLevel, LayoutPreset};
use hp_app::{AppState, t};

pub use hp_app::layout::collapsible_groups;

/// Stable id of the Settings > Interface page.
pub const PAGE_ID: &str = "interface";

/// Hooks the "Show only Hammer++ features" switch into the View > Show / hide overlay panel (cseet-tour).
pub fn register_hooks() {
    hp_app::view_overlays::register_hammerpp_only(|s| s.settings.layout.hammerpp_only, set_hammerpp_only);
}

/// Applies a preset live: settings, key bindings, controls and theme.
/// `Custom` only marks the current layout as custom.
pub fn apply_layout(state: &mut AppState, preset: LayoutPreset) {
    hp_app::layout::apply_preset(&mut state.settings, preset);
    if preset != LayoutPreset::Custom {
        crate::settings_dialog::apply_keymap_preset(state, preset.keymap());
    }
    sync_theme(state);
    state.settings_dirty = true;
}

/// "Reset layout to preset": the base preset again, groups folded.
pub fn reset_layout(state: &mut AppState) {
    let target = state.settings.layout.reset_target();
    apply_layout(state, target);
}

/// Beginner, Hammer++ or Advanced: only shows and hides things.
pub fn set_level(state: &mut AppState, level: LayoutLevel) {
    if state.settings.layout.level() != level {
        state.settings.layout.set_level(level);
        state.settings_dirty = true;
    }
}

pub fn set_hammerpp_only(state: &mut AppState, on: bool) {
    let l = &mut state.settings.layout;
    if l.hammerpp_only != on {
        l.level = Some(if on { LayoutLevel::HammerPlusPlus } else { LayoutLevel::Advanced });
        l.hammerpp_only = on;
        l.mark_custom();
        state.settings_dirty = true;
    }
}

pub fn set_hammer_grey(state: &mut AppState, on: bool) {
    let l = &mut state.settings.layout;
    if l.hammer_grey != on {
        l.hammer_grey = on;
        l.mark_custom();
        state.settings_dirty = true;
        sync_theme(state);
    }
}

/// Opens or folds one group. Returns false for an unknown id.
pub fn set_group_open(state: &mut AppState, id: &str, open: bool) -> bool {
    if hp_app::layout::group(id).is_none() {
        return false;
    }
    let l = &mut state.settings.layout;
    if l.group_shown(id) != open {
        if open && !l.hammerpp_only {
            return true;
        }
        if !open && !l.hammerpp_only {
            // Folding one group of the full layout: switch to the folded mode,
            // with every other group open. The level stays Advanced.
            l.level = Some(l.level());
            l.hammerpp_only = true;
            l.expanded = hp_app::layout::EXTRA_GROUPS.iter().map(|g| g.id.to_owned()).collect();
        }
        l.set_group_shown(id, open);
        l.mark_custom();
        state.settings_dirty = true;
    }
    true
}

fn sync_theme(state: &AppState) {
    hp_app::theme::set_hammer_grey(state.settings.layout.hammer_grey);
    hp_app::theme::set_monochrome(state.settings.ui.monochrome);
    hp_app::theme::request_reapply();
}

fn group_label(g: &ExtraGroup) -> String {
    t!(g.label_key).to_owned()
}

/// One checkbox per group (all groups, or those of one place).
pub fn group_checkboxes(ui: &mut Ui, state: &mut AppState, place: Option<GroupPlace>) {
    for g in collapsible_groups().iter().filter(|g| place.is_none_or(|p| g.place == p)) {
        let mut open = state.settings.layout.group_shown(g.id);
        let r = ui.push_id(g.widget_id(), |ui| ui.checkbox(&mut open, group_label(g))).inner;
        hp_app::anchors::record(ui.ctx(), g.id, r.rect);
        if r.on_hover_text(t!("shell.layout.group_tip")).changed() {
            set_group_open(state, g.id, open);
        }
    }
}

/// The "More tools" button under the tool palette while extras are folded.
pub fn palette_extras_button(ui: &mut Ui, state: &mut AppState, size: egui::Vec2) {
    let folded = collapsible_groups()
        .iter()
        .filter(|g| g.place == GroupPlace::ToolPalette && !state.settings.layout.group_shown(g.id))
        .count();
    let text = if folded > 0 { format!("⋯ {folded}") } else { "⋯".to_owned() };
    let id = egui::Id::unique(hp_app::layout::PALETTE_EXTRAS_BUTTON);
    let r = ui.push_id(id, |ui| ui.add_sized(size, egui::Button::new(text).frame(true))).inner;
    hp_app::anchors::record(ui.ctx(), hp_app::anchors::LAYOUT_PALETTE_EXTRAS, r.rect);
    let r = r.on_hover_text(t!("shell.layout.more_tools_tip"));
    egui::Popup::menu(&r).id(id.with("popup")).show(|ui| {
        ui.label(RichText::new(t!("shell.layout.more_tools")).strong());
        group_checkboxes(ui, state, Some(GroupPlace::ToolPalette));
        crate::common::close_on_escape(ui);
    });
}

pub(crate) fn pages() -> Vec<Box<dyn SettingsPage>> {
    vec![Box::new(InterfacePage)]
}

struct InterfacePage;

impl SettingsPage for InterfacePage {
    fn id(&self) -> &'static str {
        PAGE_ID
    }

    fn label(&self) -> String {
        t!("shell.layout.page").to_owned()
    }

    fn icon(&self) -> &'static str {
        "🗔"
    }

    fn order(&self) -> i32 {
        page_order::GENERAL + 10
    }

    fn ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        interface_ui(ui, state);
    }

    fn reset(&mut self, state: &mut AppState) {
        apply_layout(state, LayoutPreset::HammerPro);
    }
}

pub fn interface_ui(ui: &mut Ui, state: &mut AppState) {
    crate::common::heading(ui, t!("shell.layout.heading"));
    ui.label(RichText::new(t!("shell.layout.intro")).small());
    ui.add_space(4.0);
    let current = state.settings.layout.preset;
    let row = ui.horizontal_wrapped(|ui| {
        for p in LayoutPreset::CHOICES {
            let on = current == p;
            let b = egui::Button::selectable(on, t!(p.label_key())).min_size(egui::vec2(140.0, 28.0));
            let r = ui.push_id(format!("hp_layout/preset/{}", p.id()), |ui| ui.add(b)).inner;
            let tip = match p {
                LayoutPreset::Custom => t!("shell.layout.preset_custom_tip"),
                _ => t!("shell.layout.preset_tip"),
            };
            if r.on_hover_text(tip).clicked() && !on {
                apply_layout(state, p);
            }
        }
    });
    hp_app::anchors::record(ui.ctx(), hp_app::anchors::LAYOUT_PRESETS, row.response.rect);
    let base = state.settings.layout.reset_target();
    let reset = ui.push_id("hp_layout/reset", |ui| ui.button(t!("shell.layout.reset"))).inner;
    hp_app::anchors::record(ui.ctx(), hp_app::anchors::LAYOUT_RESET, reset.rect);
    if reset.on_hover_text(format!("{} ({})", t!("shell.layout.reset_tip"), t!(base.label_key()))).clicked() {
        reset_layout(state);
    }
    ui.add_space(8.0);
    let mut only = state.settings.layout.hammerpp_only;
    let r = ui.push_id("hp_layout/hammerpp_only", |ui| ui.checkbox(&mut only, t!("shell.layout.hammerpp_only"))).inner;
    hp_app::anchors::record(ui.ctx(), hp_app::anchors::LAYOUT_HAMMERPP_ONLY, r.rect);
    if r.on_hover_text(t!("shell.layout.hammerpp_only_tip")).changed() {
        set_hammerpp_only(state, only);
    }
    let mut grey = state.settings.layout.hammer_grey;
    if ui.checkbox(&mut grey, t!("shell.layout.hammer_grey")).on_hover_text(t!("shell.layout.hammer_grey_tip")).changed() {
        set_hammer_grey(state, grey);
        hp_app::theme::apply(ui.ctx(), state.settings.ui.theme, state.settings.ui.ui_scale);
    }
    crate::common::heading(ui, t!("shell.layout.groups"));
    ui.label(RichText::new(t!("shell.layout.groups_intro")).small());
    ui.add_enabled_ui(state.settings.layout.hammerpp_only, |ui| group_checkboxes(ui, state, None));
}

pub(crate) const TR: TrTable = &[
    ("shell.layout.page", "Interface", "Interface"),
    ("shell.layout.heading", "Layout", "Disposition"),
    (
        "shell.layout.intro",
        "Arrange the whole editor like Hammer Pro, classic Hammer or Hammer++: menus, toolbars, tool palette, views, colours and shortcuts.",
        "Disposer tout l'éditeur comme Hammer Pro, Hammer classique ou Hammer++ : menus, barres d'outils, palette d'outils, vues, couleurs et raccourcis.",
    ),
    ("shell.layout.level_beginner", "Beginner", "Débutant"),
    ("shell.layout.level_hammerpp", "Hammer++", "Hammer++"),
    ("shell.layout.level_advanced", "Advanced", "Avancé"),
    ("shell.layout.preset_hammerpro", "Hammer Pro", "Hammer Pro"),
    ("shell.layout.preset_hammer", "Classic Hammer", "Hammer classique"),
    ("shell.layout.preset_hammerpp", "Hammer++", "Hammer++"),
    ("shell.layout.preset_hammerppdark", "Hammer++ (dark)", "Hammer++ (sombre)"),
    ("shell.layout.preset_custom", "Custom", "Personnalisée"),
    ("shell.layout.preset_tip", "Apply this layout now", "Appliquer cette disposition maintenant"),
    (
        "shell.layout.preset_custom_tip",
        "Keep your own changes of the layout",
        "Garder vos propres changements de la disposition",
    ),
    ("shell.layout.reset", "Reset layout to preset", "Réinitialiser la disposition"),
    (
        "shell.layout.reset_tip",
        "Apply the preset again and fold the extras groups",
        "Appliquer de nouveau la disposition et replier les groupes de compléments",
    ),
    ("shell.layout.hammerpp_only", "Show only Hammer++ features", "N'afficher que les fonctions de Hammer++"),
    (
        "shell.layout.hammerpp_only_tip",
        "Fold away every Hammer Pro and CSEET extra so the editor looks like Hammer++. Groups can be opened again one by one.",
        "Replier tous les compléments de Hammer Pro et CSEET pour que l'éditeur ressemble à Hammer++. Les groupes peuvent être rouverts un par un.",
    ),
    ("shell.layout.hammer_grey", "Hammer grey look", "Aspect gris de Hammer"),
    (
        "shell.layout.hammer_grey_tip",
        "The Windows grey of Hammer (with the light theme)",
        "Le gris Windows de Hammer (avec le thème clair)",
    ),
    ("shell.layout.groups", "Extras groups", "Groupes de compléments"),
    (
        "shell.layout.groups_intro",
        "Ticked groups stay visible while only Hammer++ features are shown.",
        "Les groupes cochés restent visibles quand seules les fonctions de Hammer++ sont affichées.",
    ),
    ("shell.layout.group_tip", "Show this group of Hammer Pro extras", "Afficher ce groupe de compléments Hammer Pro"),
    ("shell.layout.group.mesh_tools", "Mesh tools (extrude, bevel, loop cut, knife, slice)", "Outils de maillage (extrusion, biseau, coupe en boucle, couteau, découpe)"),
    ("shell.layout.group.spline_tools", "Spline tools (curve, road, pipe, catwalk, spline, foliage)", "Outils de splines (courbe, route, tuyau, passerelle, spline, végétation)"),
    ("shell.layout.group.helper_tools", "Helpers (measure, prop to brushes, Blender, isolate)", "Assistants (mesure, prop en brushes, Blender, isoler)"),
    ("shell.layout.group.toolbar_display", "Extra toolbar buttons (player view, detail, ropes...)", "Boutons supplémentaires (vue joueur, détails, cordes...)"),
    ("shell.layout.group.dock_panels", "Extra panels (outliner, map assets, lighting, history)", "Panneaux supplémentaires (arborescence, ressources, éclairage, historique)"),
    ("shell.layout.group.status_audit", "Status bar checks (problems, limits, lighting, MCP)", "Vérifications de la barre d'état (problèmes, limites, éclairage, MCP)"),
    ("shell.layout.group.menus", "Team Mapping, MCP and Other menus", "Menus Team Mapping, MCP et Autre"),
    ("shell.layout.menu_extras", "CSEET extras", "Compléments CSEET"),
    (
        "shell.layout.menu_extras_tip",
        "The Hammer Pro menus that the Hammer layouts fold away",
        "Les menus Hammer Pro que les dispositions Hammer replient",
    ),
    ("shell.layout.more_tools", "More tools", "Plus d'outils"),
    (
        "shell.layout.more_tools_tip",
        "Hammer Pro tools folded away by \"Show only Hammer++ features\"",
        "Outils Hammer Pro repliés par « N'afficher que les fonctions de Hammer++ »",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use hp_app::actions::KeymapPreset;
    use hp_app::settings::{NavScheme, ThemeChoice};

    #[test]
    fn apply_sets_keys_theme_and_folds() {
        let mut state = hp_app::testing::test_state();
        apply_layout(&mut state, LayoutPreset::HammerPlusPlus);
        assert_eq!(state.keys.preset(), KeymapPreset::HammerPlusPlus);
        assert_eq!(state.settings.workflow.nav_scheme, NavScheme::HammerPlusPlus);
        assert_eq!(state.settings.ui.theme, ThemeChoice::Light);
        assert!(state.settings.layout.hammerpp_only);
        assert!(hp_app::theme::take_reapply(), "the theme is applied on the next frame");
        assert!(state.settings_dirty);
        assert!(set_group_open(&mut state, "extras.spline_tools", true));
        assert_eq!(state.settings.layout.preset, LayoutPreset::Custom);
        assert!(!set_group_open(&mut state, "nope", true));
        reset_layout(&mut state);
        assert_eq!(state.settings.layout.preset, LayoutPreset::HammerPlusPlus);
        assert!(!state.settings.layout.group_shown("extras.spline_tools"));
        apply_layout(&mut state, LayoutPreset::HammerPro);
        assert_eq!(state.keys.preset(), KeymapPreset::HammerPro);
        assert!(!state.settings.layout.hammerpp_only);
        hp_app::theme::set_hammer_grey(false);
    }

    #[test]
    fn hammerpp_dark_stays_dark_after_reset() {
        let mut state = hp_app::testing::test_state();
        apply_layout(&mut state, LayoutPreset::HammerPlusPlusDark);
        assert_eq!(state.keys.preset(), KeymapPreset::HammerPlusPlus);
        assert_eq!(state.settings.workflow.nav_scheme, NavScheme::HammerPlusPlus);
        assert_eq!(state.settings.ui.theme, ThemeChoice::Dark);
        assert!(state.settings.layout.hammerpp_only && !state.settings.layout.hammer_grey);
        assert!(set_group_open(&mut state, "extras.spline_tools", true));
        assert_eq!(state.settings.layout.preset, LayoutPreset::Custom);
        reset_layout(&mut state);
        assert_eq!(state.settings.layout.preset, LayoutPreset::HammerPlusPlusDark);
        assert_eq!(state.settings.ui.theme, ThemeChoice::Dark, "reset keeps it dark");
        assert!(!state.settings.layout.hammer_grey);
        assert!(!state.settings.layout.group_shown("extras.spline_tools"));
        crate::register_translations();
        hp_app::testing::run_ui(&mut state, interface_ui);
        apply_layout(&mut state, LayoutPreset::HammerPro);
        hp_app::theme::set_hammer_grey(false);
    }

    #[test]
    fn folding_one_group_of_the_full_layout_keeps_the_others() {
        let mut state = hp_app::testing::test_state();
        set_group_open(&mut state, "extras.menus", false);
        let l = &state.settings.layout;
        assert!(l.hammerpp_only && !l.group_shown("extras.menus") && l.group_shown("extras.mesh_tools"));
    }

    #[test]
    fn the_overlay_panel_drives_the_switch() {
        register_hooks();
        let (get, set) = hp_app::view_overlays::hammerpp_only_hook().expect("registered");
        let mut state = hp_app::testing::test_state();
        assert!(!get(&state));
        set(&mut state, true);
        assert!(get(&state) && state.settings.layout.hammerpp_only);
        set(&mut state, false);
        assert!(!get(&state));
    }

    #[test]
    fn palette_hides_folded_tools() {
        let mut state = hp_app::testing::test_state();
        let all = crate::tool_strip::shown_items_for(&state.settings.layout).len();
        apply_layout(&mut state, LayoutPreset::HammerPlusPlus);
        let folded = crate::tool_strip::shown_items_for(&state.settings.layout);
        assert!(folded.len() < all);
        assert!(!folded.contains(&crate::tool_strip::PaletteItem::Tool(hp_app::ToolId::Road)));
        assert!(folded.contains(&crate::tool_strip::PaletteItem::Tool(hp_app::ToolId::Block)));
        apply_layout(&mut state, LayoutPreset::HammerPro);
    }

    #[test]
    fn interface_page_and_menus_render() {
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        apply_layout(&mut state, LayoutPreset::ClassicHammer);
        hp_app::testing::run_ui(&mut state, interface_ui);
        hp_app::testing::run_ui(&mut state, crate::menu::menu_bar);
        hp_app::testing::run_ui(&mut state, crate::toolbar::toolbar);
        hp_app::testing::run_ui(&mut state, crate::tool_strip::tool_palette);
        apply_layout(&mut state, LayoutPreset::HammerPro);
        hp_app::theme::set_hammer_grey(false);
    }
}
