//! CSEET GUI layout presets (Hammer Pro, classic Hammer, Hammer++) and the
//! collapsible groups of Hammer Pro / CSEET-only extras.
//!
//! The ids in this file are stable: the in-editor tutorial (branch cseet-tour)
//! points at them. Never rename an id; add new ones instead.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::actions::{Action, KeymapPreset};
use crate::settings::{NavScheme, Settings, ThemeChoice};
use crate::tool::ToolId;

/// Which editor the whole GUI imitates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LayoutPreset {
    #[default]
    HammerPro,
    ClassicHammer,
    HammerPlusPlus,
    /// Hammer++ with Hammer Pro's dark theme (no grey look).
    HammerPlusPlusDark,
    /// A preset changed by hand; `LayoutSettings::base` remembers which one.
    Custom,
}

impl LayoutPreset {
    /// The presets that can be applied.
    pub const ALL: [LayoutPreset; 4] = [
        LayoutPreset::HammerPro,
        LayoutPreset::ClassicHammer,
        LayoutPreset::HammerPlusPlus,
        LayoutPreset::HammerPlusPlusDark,
    ];
    /// The choices of Settings > Interface (the presets, then Custom).
    pub const CHOICES: [LayoutPreset; 5] = [
        LayoutPreset::HammerPro,
        LayoutPreset::ClassicHammer,
        LayoutPreset::HammerPlusPlus,
        LayoutPreset::HammerPlusPlusDark,
        LayoutPreset::Custom,
    ];

    /// Stable id (settings, MCP, tutorial).
    pub fn id(self) -> &'static str {
        match self {
            LayoutPreset::HammerPro => "hammerpro",
            LayoutPreset::ClassicHammer => "hammer",
            LayoutPreset::HammerPlusPlus => "hammerpp",
            LayoutPreset::HammerPlusPlusDark => "hammerppdark",
            LayoutPreset::Custom => "custom",
        }
    }

    pub fn from_id(id: &str) -> Option<LayoutPreset> {
        LayoutPreset::CHOICES.into_iter().find(|p| p.id().eq_ignore_ascii_case(id.trim()))
    }

    pub fn label_key(self) -> &'static str {
        match self {
            LayoutPreset::HammerPro => "shell.layout.preset_hammerpro",
            LayoutPreset::ClassicHammer => "shell.layout.preset_hammer",
            LayoutPreset::HammerPlusPlus => "shell.layout.preset_hammerpp",
            LayoutPreset::HammerPlusPlusDark => "shell.layout.preset_hammerppdark",
            LayoutPreset::Custom => "shell.layout.preset_custom",
        }
    }

    pub fn keymap(self) -> KeymapPreset {
        match self {
            LayoutPreset::HammerPro | LayoutPreset::Custom => KeymapPreset::HammerPro,
            LayoutPreset::ClassicHammer => KeymapPreset::Hammer,
            LayoutPreset::HammerPlusPlus | LayoutPreset::HammerPlusPlusDark => KeymapPreset::HammerPlusPlus,
        }
    }

    pub fn nav(self) -> NavScheme {
        match self {
            LayoutPreset::HammerPro | LayoutPreset::Custom => NavScheme::HammerPro,
            LayoutPreset::ClassicHammer => NavScheme::Hammer,
            LayoutPreset::HammerPlusPlus | LayoutPreset::HammerPlusPlusDark => NavScheme::HammerPlusPlus,
        }
    }

    pub fn from_keymap(k: KeymapPreset) -> LayoutPreset {
        match k {
            KeymapPreset::HammerPro => LayoutPreset::HammerPro,
            KeymapPreset::Hammer => LayoutPreset::ClassicHammer,
            KeymapPreset::HammerPlusPlus => LayoutPreset::HammerPlusPlus,
        }
    }

    /// Hammer-like presets: grey theme, Hammer menus, extras folded away.
    pub fn is_hammer_like(self) -> bool {
        self != LayoutPreset::HammerPro
    }
}

/// How much of the editor is shown. Only shows and hides things: the shortcuts,
/// the camera and the colours stay as they are (a `LayoutPreset` sets those).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum LayoutLevel {
    /// The tools and buttons of Valve's Hammer.
    Beginner,
    /// Beginner plus the extras of Hammer++.
    HammerPlusPlus,
    /// Everything Hammer Pro and CSEET have.
    #[default]
    Advanced,
}

impl LayoutLevel {
    pub const ALL: [LayoutLevel; 3] = [LayoutLevel::Beginner, LayoutLevel::HammerPlusPlus, LayoutLevel::Advanced];

    /// Stable id (settings, MCP, widget ids).
    pub fn id(self) -> &'static str {
        match self {
            LayoutLevel::Beginner => "beginner",
            LayoutLevel::HammerPlusPlus => "hammerpp",
            LayoutLevel::Advanced => "advanced",
        }
    }

    pub fn from_id(id: &str) -> Option<LayoutLevel> {
        LayoutLevel::ALL.into_iter().find(|l| l.id().eq_ignore_ascii_case(id.trim()))
    }

    pub fn label_key(self) -> &'static str {
        match self {
            LayoutLevel::Beginner => "shell.layout.level_beginner",
            LayoutLevel::HammerPlusPlus => "shell.layout.level_hammerpp",
            LayoutLevel::Advanced => "shell.layout.level_advanced",
        }
    }
}

/// The hand changes of one level, kept while another level is shown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LevelState {
    pub hammerpp_only: bool,
    pub expanded: BTreeSet<String>,
}

/// Sizes of the short names under the icons.
pub const NAME_SIZES: [u8; 3] = [6, 7, 8];

/// Saved with the settings (`layout`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutSettings {
    pub preset: LayoutPreset,
    /// "Show only Hammer++ features": folds every extras group away.
    pub hammerpp_only: bool,
    /// Groups opened again by hand while `hammerpp_only` is on.
    pub expanded: BTreeSet<String>,
    /// The Windows-grey look of Hammer (with the light theme).
    pub hammer_grey: bool,
    /// The last preset applied: what "Reset layout to preset" goes back to.
    pub base: LayoutPreset,
    /// Read it with `level()`: settings saved before the levels have none.
    pub level: Option<LayoutLevel>,
    /// What was opened or folded by hand in the levels not shown now.
    pub level_states: BTreeMap<LayoutLevel, LevelState>,
    /// Short names under the icons of the tool palette and the toolbar.
    pub icon_names: bool,
    /// Size of those names in points, one of `NAME_SIZES`.
    pub name_size: u8,
    /// The explanation box when the mouse rests on an icon.
    pub hover_help: bool,
    /// Icons of the user's own Hammer. None: only in Beginner.
    pub original_icons: Option<bool>,
    /// The right side like Hammer++ (Select, Current texture, VisGroups, Objects).
    pub hammer_dock: bool,
    /// Width of that right side. The width of the normal one (`ui.dock_width`) stays as it is.
    pub hammer_dock_width: u16,
    /// Panels opened as windows next to it, by their dock key ("models", "package/history").
    pub dock_windows: BTreeSet<String>,
    /// Entity properties in a window of their own. None: on, except in Advanced.
    pub properties_popup: Option<bool>,
    /// The toolbar tab shown in Advanced (ids of `hp_ui_shell::toolbar`).
    pub toolbar_tab: String,
    /// Place and size of that window: x, y, width, height.
    pub properties_rect: Option<[i32; 4]>,
}

/// Width of the Hammer++ right side in egui units.
pub const HAMMER_DOCK_WIDTH: u16 = 194;

/// The dock key of the panel an action shows, for the actions that only do that.
pub fn dock_key_of(action: Action) -> Option<&'static str> {
    Some(match action {
        Action::ShowTextureBrowser => "textures",
        Action::ShowEntityProperties => "entity",
        Action::ShowModelBrowser => "models",
        Action::ShowVisgroups => "visgroups",
        Action::ShowOutliner => "outliner",
        Action::ShowPrefabs => "package/prefabs",
        Action::ShowHistory => "package/history",
        Action::ShowLighting => "package/lighting",
        Action::ShowMapAssets => "package/map_assets",
        Action::ShowBudget => "package/budget",
        _ => return None,
    })
}

/// The toolbar tab with the buttons of every day.
pub const TAB_EVERYDAY: &str = "everyday";

impl Default for LayoutSettings {
    fn default() -> Self {
        Self {
            preset: LayoutPreset::default(),
            hammerpp_only: false,
            expanded: BTreeSet::new(),
            hammer_grey: false,
            base: LayoutPreset::default(),
            level: None,
            level_states: BTreeMap::new(),
            icon_names: true,
            name_size: 7,
            hover_help: true,
            original_icons: None,
            hammer_dock: true,
            hammer_dock_width: HAMMER_DOCK_WIDTH,
            dock_windows: BTreeSet::new(),
            properties_popup: None,
            toolbar_tab: TAB_EVERYDAY.to_owned(),
            properties_rect: None,
        }
    }
}

/// Where a collapsible group lives in the GUI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GroupPlace {
    ToolPalette,
    Toolbar,
    Dock,
    StatusBar,
    MenuBar,
}

impl GroupPlace {
    pub fn id(self) -> &'static str {
        match self {
            GroupPlace::ToolPalette => "tool_palette",
            GroupPlace::Toolbar => "toolbar",
            GroupPlace::Dock => "dock",
            GroupPlace::StatusBar => "status_bar",
            GroupPlace::MenuBar => "menu_bar",
        }
    }
}

/// One collapsible group of Hammer Pro / CSEET-only GUI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtraGroup {
    /// Stable id. Its expander widget uses the egui id salt `widget_id()`.
    pub id: &'static str,
    pub label_key: &'static str,
    pub place: GroupPlace,
    pub tools: &'static [ToolId],
    pub actions: &'static [Action],
    /// Toolbar item ids, dock tab ids, status segment ids or top menu ids.
    pub widgets: &'static [&'static str],
}

impl ExtraGroup {
    pub fn widget_id(&self) -> String {
        format!("hp_extras/{}", self.id)
    }
}

pub const MENU_TEAM: &str = "menu_team_mapping";
pub const MENU_MCP: &str = "menu_mcp";
pub const MENU_OTHER: &str = "menu_other";
pub const PALETTE_ISOLATE: &str = "palette_isolate";
/// Widget id of the "More tools" expander at the bottom of the tool palette.
pub const PALETTE_EXTRAS_BUTTON: &str = "hp_extras/palette_button";
/// Widget id of the "CSEET extras" submenu that holds the folded top menus.
pub const MENU_EXTRAS: &str = "hp_extras/menu";

pub const EXTRA_GROUPS: &[ExtraGroup] = &[
    ExtraGroup {
        id: "extras.mesh_tools",
        label_key: "shell.layout.group.mesh_tools",
        place: GroupPlace::ToolPalette,
        tools: &[ToolId::Extrude, ToolId::Bevel, ToolId::LoopCut, ToolId::Knife, ToolId::Slice],
        actions: &[],
        widgets: &[],
    },
    ExtraGroup {
        id: "extras.spline_tools",
        label_key: "shell.layout.group.spline_tools",
        place: GroupPlace::ToolPalette,
        tools: &[ToolId::Curve, ToolId::Road, ToolId::Pipe, ToolId::Catwalk, ToolId::Spline, ToolId::Foliage],
        actions: &[],
        widgets: &[],
    },
    ExtraGroup {
        id: "extras.helper_tools",
        label_key: "shell.layout.group.helper_tools",
        place: GroupPlace::ToolPalette,
        tools: &[ToolId::Measure, ToolId::Deform],
        actions: &[Action::BrushesToProp, Action::PropToBrushes, Action::SendToBlender],
        widgets: &[PALETTE_ISOLATE],
    },
    ExtraGroup {
        id: "extras.toolbar_display",
        label_key: "shell.layout.group.toolbar_display",
        place: GroupPlace::Toolbar,
        tools: &[],
        actions: &[
            Action::ToggleDispWalkable,
            Action::ToggleCollisionOnly,
            Action::ToggleFogVolumes,
            Action::ToggleDetailPreview,
            Action::SimulateRopes,
            Action::TogglePlayerView,
        ],
        widgets: &["primitive_stats"],
    },
    ExtraGroup {
        id: "extras.dock_panels",
        label_key: "shell.layout.group.dock_panels",
        place: GroupPlace::Dock,
        tools: &[],
        actions: &[],
        widgets: &["map_assets", "lighting", "history", "outliner"],
    },
    ExtraGroup {
        id: "extras.status_audit",
        label_key: "shell.layout.group.status_audit",
        place: GroupPlace::StatusBar,
        tools: &[],
        actions: &[],
        widgets: &["health_problems", "health_limits", "lighting", "launch_game", "mcp_server", "shell_fps"],
    },
    ExtraGroup {
        id: "extras.menus",
        label_key: "shell.layout.group.menus",
        place: GroupPlace::MenuBar,
        tools: &[],
        actions: &[],
        widgets: &[MENU_TEAM, MENU_MCP, MENU_OTHER],
    },
];

/// Tools that classic Hammer (Source SDK 2013) does not have; Hammer++ does.
pub const HAMMERPP_ONLY_TOOLS: &[ToolId] = &[ToolId::Polygon, ToolId::Sprinkle, ToolId::Physics];
/// Tools that Valve's Hammer keeps elsewhere (paths) or shows as a toolbar button (cordon): not in the Beginner palette.
pub const NOT_BEGINNER_TOOLS: &[ToolId] = &[ToolId::Path, ToolId::Cordon];
/// Toolbar buttons that only Hammer++ has (hidden by the classic Hammer preset).
pub const HAMMERPP_ONLY_TOOLBAR: &[&str] = &["toggle_skybox_3d", "toggle_fog_preview", "toggle_particles"];

/// The collapsible groups (stable ids), for the tutorial and the settings page.
pub fn collapsible_groups() -> &'static [ExtraGroup] {
    EXTRA_GROUPS
}

pub fn group(id: &str) -> Option<&'static ExtraGroup> {
    EXTRA_GROUPS.iter().find(|g| g.id == id)
}

impl LayoutSettings {
    pub fn level(&self) -> LayoutLevel {
        self.level.unwrap_or_else(|| {
            if !self.hammerpp_only {
                LayoutLevel::Advanced
            } else if self.preset == LayoutPreset::ClassicHammer {
                LayoutLevel::Beginner
            } else {
                LayoutLevel::HammerPlusPlus
            }
        })
    }

    /// Shows another level. What was opened or folded by hand comes back with its level.
    pub fn set_level(&mut self, level: LayoutLevel) {
        let old = self.level();
        if old == level {
            self.level = Some(level);
            return;
        }
        let state = LevelState { hammerpp_only: self.hammerpp_only, expanded: std::mem::take(&mut self.expanded) };
        self.level_states.insert(old, state);
        let next = self.level_states.remove(&level).unwrap_or_else(|| LevelState {
            hammerpp_only: level != LayoutLevel::Advanced,
            expanded: BTreeSet::new(),
        });
        self.hammerpp_only = next.hammerpp_only;
        self.expanded = next.expanded;
        self.level = Some(level);
        self.mark_custom();
    }

    pub fn use_original_icons(&self) -> bool {
        self.original_icons.unwrap_or(self.level() == LayoutLevel::Beginner)
    }

    pub fn use_properties_popup(&self) -> bool {
        self.properties_popup.unwrap_or(self.level() != LayoutLevel::Advanced)
    }

    /// Whether the option bar under the toolbar is drawn. In Beginner only for the tools that need it: Hammer
    /// has none for the others.
    pub fn option_bar_shown(&self, tool: ToolId) -> bool {
        use ToolId as T;
        self.level() != LayoutLevel::Beginner
            || !matches!(tool, T::Select | T::Camera | T::Decal | T::Overlay | T::Vertex)
    }

    /// The size of the names in egui units (6 pt is 8 pixels at 100 %), or None while they are switched off.
    pub fn shown_name_size(&self) -> Option<f32> {
        let (min, max) = (NAME_SIZES[0], NAME_SIZES[NAME_SIZES.len() - 1]);
        self.icon_names.then(|| f32::from(self.name_size.clamp(min, max)) * 4.0 / 3.0)
    }

    /// Whether a group is open (drawn).
    pub fn group_shown(&self, id: &str) -> bool {
        !self.hammerpp_only || self.expanded.contains(id)
    }

    pub fn set_group_shown(&mut self, id: &str, shown: bool) {
        if shown {
            self.expanded.insert(id.to_owned());
        } else {
            self.expanded.remove(id);
        }
    }

    fn folded(&self) -> impl Iterator<Item = &'static ExtraGroup> + '_ {
        EXTRA_GROUPS.iter().filter(|g| !self.group_shown(g.id))
    }

    fn classic_strict(&self) -> bool {
        self.level() == LayoutLevel::Beginner && self.hammerpp_only
    }

    pub fn tool_shown(&self, tool: ToolId) -> bool {
        if self.classic_strict() && (HAMMERPP_ONLY_TOOLS.contains(&tool) || NOT_BEGINNER_TOOLS.contains(&tool)) {
            return false;
        }
        !self.folded().any(|g| g.tools.contains(&tool))
    }

    pub fn action_shown(&self, action: Action) -> bool {
        !self.folded().any(|g| g.actions.contains(&action))
    }

    /// Toolbar item ids, dock tab ids, status segment ids and top menu ids.
    pub fn widget_shown(&self, id: &str) -> bool {
        if self.classic_strict() && HAMMERPP_ONLY_TOOLBAR.contains(&id) {
            return false;
        }
        !self.folded().any(|g| g.widgets.contains(&id) || g.actions.iter().any(|a| a.id() == id))
    }

    /// A hand change of the layout: the preset becomes Custom (base kept).
    pub fn mark_custom(&mut self) {
        if self.preset != LayoutPreset::Custom {
            self.base = self.preset;
            self.preset = LayoutPreset::Custom;
        }
    }

    /// The preset "Reset layout to preset" applies.
    pub fn reset_target(&self) -> LayoutPreset {
        if self.preset == LayoutPreset::Custom { self.base } else { self.preset }
    }

    /// Ids of the groups folded away right now.
    pub fn folded_ids(&self) -> Vec<&'static str> {
        self.folded().map(|g| g.id).collect()
    }
}

/// Toolbar group order of Hammer: file, edit, then the map and view bars.
pub const HAMMER_TOOLBAR_ORDER: &[&str] =
    &["file", "edit", "groups", "hide", "grid", "cordon", "show", "display", "render"];

/// Everything of a preset that lives in the settings. The key bindings are
/// re-applied by the shell, which owns them.
pub fn apply_preset(s: &mut Settings, preset: LayoutPreset) {
    if preset == LayoutPreset::Custom {
        s.layout.mark_custom();
        return;
    }
    s.layout.preset = preset;
    s.layout.base = preset;
    s.layout.expanded.clear();
    s.layout.level_states.clear();
    s.layout.level = Some(match preset {
        LayoutPreset::HammerPro => LayoutLevel::Advanced,
        LayoutPreset::ClassicHammer => LayoutLevel::Beginner,
        _ => LayoutLevel::HammerPlusPlus,
    });
    s.workflow.keymap_preset = preset.keymap();
    s.workflow.nav_scheme = preset.nav();
    // 2x2 grid of Hammer: 3D top-left, Top top-right, Front bottom-left, Side bottom-right.
    s.ui.quadrants = [0, 1, 2, 3];
    s.ui.split_x = 0.5;
    s.ui.split_y = 0.5;
    s.workflow.show_toolbar = true;
    s.workflow.show_tool_palette = true;
    s.workflow.show_status_bar = true;
    s.workflow.tool_palette_columns = 1;
    s.ui.show_texture_browser = true;
    s.ui.show_visgroups = true;
    s.ui.show_entity_properties = true;
    s.ui.monochrome = false;
    let view = crate::settings::ViewSettings::default();
    match preset {
        LayoutPreset::HammerPro => {
            s.layout.hammerpp_only = false;
            s.layout.hammer_grey = false;
            s.ui.theme = ThemeChoice::Dark;
            s.ui.dock_width = crate::settings::UiSettings::default().dock_width;
            s.workflow.toolbar_order = Vec::new();
            s.view.background_2d = view.background_2d;
            s.view.background_3d = view.background_3d;
            s.view.selection_color = view.selection_color;
        }
        LayoutPreset::ClassicHammer
        | LayoutPreset::HammerPlusPlus
        | LayoutPreset::HammerPlusPlusDark
        | LayoutPreset::Custom => {
            s.layout.hammerpp_only = true;
            // Hammer++ (dark) keeps Hammer Pro's dark theme.
            let dark = preset == LayoutPreset::HammerPlusPlusDark;
            s.layout.hammer_grey = !dark;
            s.ui.theme = if dark { ThemeChoice::Dark } else { ThemeChoice::Light };
            // Hammer's object bar is narrow.
            s.ui.dock_width = 260.0;
            s.ui.show_outliner = false;
            s.ui.show_console = false;
            s.workflow.toolbar_order = HAMMER_TOOLBAR_ORDER.iter().map(|g| (*g).to_owned()).collect();
            // Hammer: black 2D and 3D backgrounds, pure red selection.
            s.view.background_2d = [0, 0, 0];
            s.view.background_3d = [0, 0, 0];
            s.view.selection_color = [255, 0, 0];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_stable_and_unique() {
        let ids: Vec<&str> = collapsible_groups().iter().map(|g| g.id).collect();
        let set: BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!(ids.len(), set.len());
        for id in [
            "extras.mesh_tools",
            "extras.spline_tools",
            "extras.helper_tools",
            "extras.toolbar_display",
            "extras.dock_panels",
            "extras.status_audit",
            "extras.menus",
        ] {
            assert!(group(id).is_some(), "{id} is referenced by the tutorial");
        }
        assert_eq!(group("extras.menus").unwrap().widget_id(), "hp_extras/extras.menus");
        for p in LayoutPreset::ALL {
            assert_eq!(LayoutPreset::from_id(p.id()), Some(p));
            if p != LayoutPreset::HammerPlusPlusDark {
                assert_eq!(LayoutPreset::from_keymap(p.keymap()), p);
            }
        }
    }

    #[test]
    fn toolbar_ids_of_the_groups_exist() {
        for g in collapsible_groups() {
            for a in g.actions {
                assert!(!a.id().is_empty());
            }
        }
        for id in HAMMERPP_ONLY_TOOLBAR {
            assert!(Action::ALL.iter().any(|a| a.id() == *id), "{id} is an action id");
        }
    }

    #[test]
    fn hammerpp_only_folds_and_groups_reopen() {
        let mut l = LayoutSettings::default();
        assert!(l.tool_shown(ToolId::Road) && l.widget_shown(MENU_MCP));
        assert!(l.folded_ids().is_empty());
        l.hammerpp_only = true;
        assert_eq!(l.folded_ids().len(), EXTRA_GROUPS.len());
        assert!(!l.tool_shown(ToolId::Road));
        assert!(!l.tool_shown(ToolId::Extrude));
        assert!(!l.action_shown(Action::SendToBlender));
        assert!(!l.widget_shown(Action::TogglePlayerView.id()));
        assert!(!l.widget_shown("map_assets"));
        assert!(!l.widget_shown(MENU_TEAM));
        assert!(l.tool_shown(ToolId::Block) && l.tool_shown(ToolId::Clip) && l.tool_shown(ToolId::Polygon));
        assert!(l.widget_shown("toggle_skybox_3d"));
        l.set_group_shown("extras.spline_tools", true);
        assert!(l.tool_shown(ToolId::Road));
        assert!(!l.tool_shown(ToolId::Extrude));
        l.preset = LayoutPreset::ClassicHammer;
        assert!(!l.tool_shown(ToolId::Polygon), "classic Hammer has no polygon tool");
        assert!(!l.widget_shown("toggle_skybox_3d"));
        l.set_group_shown("extras.spline_tools", false);
        assert!(!l.tool_shown(ToolId::Road));
    }

    #[test]
    fn presets_set_the_settings_and_persist() {
        let mut s = Settings::default();
        apply_preset(&mut s, LayoutPreset::HammerPlusPlus);
        assert_eq!(s.layout.preset, LayoutPreset::HammerPlusPlus);
        assert!(s.layout.hammerpp_only && s.layout.hammer_grey);
        assert_eq!(s.ui.theme, ThemeChoice::Light);
        assert_eq!(s.ui.quadrants, [0, 1, 2, 3]);
        assert_eq!(s.view.background_2d, [0, 0, 0]);
        assert_eq!(s.workflow.keymap_preset, KeymapPreset::HammerPlusPlus);
        assert_eq!(s.workflow.nav_scheme, NavScheme::HammerPlusPlus);
        assert_eq!(s.workflow.toolbar_order[0], "file");
        s.layout.set_group_shown("extras.menus", true);
        let json = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.layout, s.layout, "the state persists");
        s.layout.mark_custom();
        assert_eq!(s.layout.preset, LayoutPreset::Custom);
        assert_eq!(s.layout.reset_target(), LayoutPreset::HammerPlusPlus);
        apply_preset(&mut s, LayoutPreset::Custom);
        assert_eq!(s.layout.base, LayoutPreset::HammerPlusPlus, "custom keeps the base");
        let target = s.layout.reset_target();
        apply_preset(&mut s, target);
        assert_eq!(s.layout.preset, LayoutPreset::HammerPlusPlus);
        assert!(s.layout.expanded.is_empty(), "reset folds the groups again");
        apply_preset(&mut s, LayoutPreset::HammerPro);
        assert!(!s.layout.hammerpp_only && !s.layout.hammer_grey);
        assert_eq!(s.ui.theme, ThemeChoice::Dark);
        assert_eq!(s.view.background_2d, crate::settings::ViewSettings::default().background_2d);
    }

    #[test]
    fn hammerpp_dark_keeps_the_dark_theme_and_resets_dark() {
        let mut s = Settings::default();
        apply_preset(&mut s, LayoutPreset::HammerPlusPlusDark);
        assert_eq!(s.layout.preset, LayoutPreset::HammerPlusPlusDark);
        assert_eq!(LayoutPreset::from_id("hammerppdark"), Some(LayoutPreset::HammerPlusPlusDark));
        assert!(s.layout.hammerpp_only && !s.layout.hammer_grey);
        assert_eq!(s.ui.theme, ThemeChoice::Dark);
        assert_eq!(s.ui.quadrants, [0, 1, 2, 3]);
        assert_eq!(s.ui.dock_width, 260.0);
        assert_eq!(s.workflow.keymap_preset, KeymapPreset::HammerPlusPlus);
        assert_eq!(s.workflow.nav_scheme, NavScheme::HammerPlusPlus);
        let mut pp = Settings::default();
        apply_preset(&mut pp, LayoutPreset::HammerPlusPlus);
        assert_eq!(s.workflow.toolbar_order, pp.workflow.toolbar_order);
        assert_eq!(s.view.background_3d, pp.view.background_3d);
        s.layout.set_group_shown("extras.menus", true);
        s.layout.mark_custom();
        assert_eq!(s.layout.reset_target(), LayoutPreset::HammerPlusPlusDark);
        let target = s.layout.reset_target();
        apply_preset(&mut s, target);
        assert_eq!(s.layout.preset, LayoutPreset::HammerPlusPlusDark);
        assert!(!s.layout.hammer_grey && s.layout.expanded.is_empty());
        assert_eq!(s.ui.theme, ThemeChoice::Dark, "reset keeps it dark");
    }

    #[test]
    fn a_level_switch_loses_nothing() {
        let mut s = Settings::default();
        assert_eq!(s.layout.level(), LayoutLevel::Advanced);
        let (keys, nav, theme) = (s.workflow.keymap_preset, s.workflow.nav_scheme, s.ui.theme);
        s.layout.set_level(LayoutLevel::HammerPlusPlus);
        assert!(!s.layout.tool_shown(ToolId::Road) && s.layout.tool_shown(ToolId::Polygon));
        s.layout.set_group_shown("extras.spline_tools", true);
        s.layout.set_level(LayoutLevel::Beginner);
        assert!(!s.layout.tool_shown(ToolId::Road) && !s.layout.tool_shown(ToolId::Polygon));
        assert!(s.layout.use_original_icons() && s.layout.use_properties_popup());
        s.layout.set_level(LayoutLevel::HammerPlusPlus);
        assert!(s.layout.tool_shown(ToolId::Road), "the group opened by hand is still open");
        s.layout.set_level(LayoutLevel::Advanced);
        assert!(s.layout.folded_ids().is_empty());
        assert!(!s.layout.use_original_icons() && !s.layout.use_properties_popup());
        assert_eq!((keys, nav, theme), (s.workflow.keymap_preset, s.workflow.nav_scheme, s.ui.theme));
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.layout, s.layout);
        for l in LayoutLevel::ALL {
            assert_eq!(LayoutLevel::from_id(l.id()), Some(l));
        }
    }

    #[test]
    fn old_settings_still_load() {
        let l: LayoutSettings = serde_json::from_str(
            r#"{"preset":"HammerPlusPlus","hammerpp_only":true,"hammer_grey":true,"base":"HammerPlusPlus"}"#,
        )
        .unwrap();
        assert_eq!(l.preset, LayoutPreset::HammerPlusPlus);
        assert_eq!(l.level(), LayoutLevel::HammerPlusPlus);
        assert!(l.icon_names && l.shown_name_size().is_some_and(|s| (s - 28.0 / 3.0).abs() < 0.01));
        let dark = LayoutSettings {
            preset: LayoutPreset::HammerPlusPlusDark,
            base: LayoutPreset::HammerPlusPlusDark,
            ..Default::default()
        };
        let back: LayoutSettings = serde_json::from_str(&serde_json::to_string(&dark).unwrap()).unwrap();
        assert_eq!(back, dark);
    }
}
