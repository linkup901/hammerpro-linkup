//! CSEET: the "What's on screen" inventory. Every overlay or helper the 2D and 3D views draw, with its switch,
//! a one-line explanation and the value Hammer++ starts with. The View > Show / hide panel, the first-open hints
//! and the guided tour all read this list, so a new overlay only needs one entry here.

use crate::Action;
use crate::actions::Check;
use crate::i18n::TrTable;
use crate::settings::{ConnectionsMode, HelperScope};
use crate::state::AppState;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OverlayGroup {
    Entities,
    Helpers,
    Geometry,
    Grid,
    Diagnostics,
    Environment,
}

impl OverlayGroup {
    pub const ALL: [OverlayGroup; 6] = [
        OverlayGroup::Entities,
        OverlayGroup::Helpers,
        OverlayGroup::Geometry,
        OverlayGroup::Grid,
        OverlayGroup::Diagnostics,
        OverlayGroup::Environment,
    ];

    pub fn label_key(self) -> &'static str {
        match self {
            OverlayGroup::Entities => "overlays.group.entities",
            OverlayGroup::Helpers => "overlays.group.helpers",
            OverlayGroup::Geometry => "overlays.group.geometry",
            OverlayGroup::Grid => "overlays.group.grid",
            OverlayGroup::Diagnostics => "overlays.group.diagnostics",
            OverlayGroup::Environment => "overlays.group.environment",
        }
    }
}

/// How an overlay is switched: through its menu action (same code path as the View menu) or a setting.
#[derive(Clone, Copy)]
pub enum Backing {
    Action(Action),
    Setting { get: fn(&AppState) -> bool, set: fn(&mut AppState, bool) },
}

#[derive(Clone, Copy)]
pub struct OverlayItem {
    /// Stable id, used for hints, tour steps and widget anchors (`overlay.<id>`).
    pub id: &'static str,
    pub group: OverlayGroup,
    pub backing: Backing,
    /// The menu action that also switches it, for its shortcut and menu path.
    pub action: Option<Action>,
    /// What Hammer++ shows when it starts; `None`: not a Hammer++ overlay or left as it is.
    pub hammerpp: Option<bool>,
    /// True when this overlay is part of stock Hammer / Hammer++ (for "Show only Hammer++ features").
    pub in_hammerpp: bool,
    /// When the overlay is on and this returns true, its first-open hint may be shown.
    pub appears: Option<fn(&AppState) -> bool>,
}

impl std::fmt::Debug for OverlayItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OverlayItem").field("id", &self.id).finish()
    }
}

impl OverlayItem {
    pub fn label_key(&self) -> String {
        format!("overlays.{}", self.id)
    }

    pub fn tip_key(&self) -> String {
        format!("overlays.{}.tip", self.id)
    }

    pub fn label(&self) -> &'static str {
        crate::i18n::tr(&self.label_key())
    }

    pub fn tip(&self) -> &'static str {
        crate::i18n::tr(&self.tip_key())
    }

    pub fn anchor(&self) -> String {
        format!("overlay.{}", self.id)
    }

    pub fn is_on(&self, state: &AppState) -> bool {
        match self.backing {
            Backing::Action(a) => matches!(a.check(state), Check::Toggle(true) | Check::Radio(true)),
            Backing::Setting { get, .. } => get(state),
        }
    }

    pub fn enabled(&self, state: &AppState) -> bool {
        match self.backing {
            Backing::Action(a) => a.enabled(state),
            Backing::Setting { .. } => true,
        }
    }

    /// Switch it on or off. Action-backed overlays are requested, so they switch on the next frame exactly as
    /// if the menu entry had been clicked.
    pub fn set(&self, state: &mut AppState, on: bool) {
        if self.is_on(state) == on {
            return;
        }
        match self.backing {
            Backing::Action(a) => state.request(a),
            Backing::Setting { set, .. } => {
                set(state, on);
                state.settings_dirty = true;
            }
        }
    }

    pub fn shortcut(&self, state: &AppState) -> Option<egui::KeyboardShortcut> {
        let a = self.action.or(match self.backing {
            Backing::Action(a) => Some(a),
            Backing::Setting { .. } => None,
        })?;
        state.keys.shortcut(a)
    }
}

macro_rules! setting {
    ($($path:ident).+) => {
        Backing::Setting { get: |s| s.settings.$($path).+, set: |s, v| s.settings.$($path).+ = v }
    };
}

fn any_selected(state: &AppState, f: impl Fn(&hp_vmf::Entity) -> bool) -> bool {
    let doc = &state.doc;
    doc.selected_entity_ids().into_iter().take(64).any(|id| doc.scene().entity(id).is_some_and(|n| f(&n.entity)))
}

fn any_entity(state: &AppState, f: impl Fn(&hp_vmf::Entity) -> bool) -> bool {
    state.doc.scene().entities().iter().take(20_000).any(|(_, n)| f(&n.entity))
}

pub fn is_path_class(classname: &str) -> bool {
    matches!(
        classname,
        "path_track" | "path_corner" | "path_corner_crash" | "func_tracktrain" | "keyframe_rope" | "move_rope"
    ) || classname.starts_with("path_")
}

fn has_radius(e: &hp_vmf::Entity) -> bool {
    e.classname.starts_with("light")
        || e.classname == "ambient_generic"
        || e.get("fademaxdist").is_some_and(|v| v.trim() != "0" && !v.trim().is_empty())
}

fn has_link(e: &hp_vmf::Entity) -> bool {
    ["target", "parentname", "lightingorigin", "damagefilter"].iter().any(|k| e.get(k).is_some_and(|v| !v.is_empty()))
}

fn map_open(state: &AppState) -> bool {
    state.doc.scene().entities().iter().next().is_some()
}

pub fn items() -> &'static [OverlayItem] {
    use OverlayGroup as G;
    static ITEMS: std::sync::OnceLock<Vec<OverlayItem>> = std::sync::OnceLock::new();
    ITEMS.get_or_init(|| {
        let item = |id, group, backing, action, hammerpp, in_hammerpp| OverlayItem {
            id,
            group,
            backing,
            action,
            hammerpp,
            in_hammerpp,
            appears: None,
        };
        let mut v = vec![
            OverlayItem {
                appears: Some(|s| match s.settings.helpers.connections {
                    ConnectionsMode::All => any_entity(s, |e| !e.connections.is_empty()),
                    _ => any_selected(s, |e| !e.connections.is_empty()),
                }),
                ..item(
                    "io_lines",
                    G::Entities,
                    Backing::Setting {
                        get: |s| s.settings.helpers.connections != ConnectionsMode::Off,
                        set: |s, v| {
                            s.settings.helpers.connections =
                                if v { ConnectionsMode::Selected } else { ConnectionsMode::Off }
                        },
                    },
                    Some(Action::ToggleConnections),
                    Some(false),
                    false,
                )
            },
            item(
                "io_lines_all",
                G::Entities,
                Backing::Setting {
                    get: |s| s.settings.helpers.connections == ConnectionsMode::All,
                    set: |s, v| {
                        s.settings.helpers.connections =
                            if v { ConnectionsMode::All } else { ConnectionsMode::Selected }
                    },
                },
                None,
                Some(false),
                false,
            ),
            OverlayItem {
                appears: Some(|s| any_selected(s, has_link)),
                ..item("helper_lines", G::Entities, setting!(overlays.helper_lines), None, Some(true), true)
            },
            OverlayItem {
                appears: Some(|s| any_entity(s, |e| is_path_class(&e.classname))),
                ..item("path_lines", G::Entities, setting!(overlays.path_lines), None, Some(true), true)
            },
            item("point_entities", G::Entities, Backing::Action(Action::TogglePointEntities), None, None, true),
            item(
                "entity_names",
                G::Entities,
                setting!(helpers.show_entity_names),
                Some(Action::ToggleEntityNames),
                None,
                true,
            ),
            item("ropes", G::Entities, setting!(helpers.show_ropes), Some(Action::ToggleRopes), Some(true), true),
            item("helpers", G::Helpers, setting!(view.show_helpers), Some(Action::ToggleHelpers), Some(true), true),
            item(
                "helpers_all",
                G::Helpers,
                Backing::Setting {
                    get: |s| s.settings.helpers.helper_scope == HelperScope::All,
                    set: |s, v| {
                        s.settings.helpers.helper_scope = if v { HelperScope::All } else { HelperScope::Selected }
                    },
                },
                Some(Action::ToggleHelpersAll),
                Some(false),
                false,
            ),
            OverlayItem {
                appears: Some(|s| {
                    any_entity(s, |e| e.classname.starts_with("info_") || e.classname.starts_with("light"))
                }),
                ..item(
                    "editor_objects",
                    G::Helpers,
                    setting!(helpers.show_editor_objects),
                    Some(Action::ToggleEditorObjects),
                    Some(true),
                    true,
                )
            },
            item(
                "entity_icons",
                G::Helpers,
                setting!(helpers.show_entity_icons),
                Some(Action::ToggleEntityIcons),
                Some(true),
                true,
            ),
            OverlayItem {
                appears: Some(|s| any_selected(s, has_radius)),
                ..item("radius_spheres", G::Helpers, setting!(overlays.radius_spheres), None, Some(true), true)
            },
            item("npc_ranges", G::Helpers, setting!(overlays.npc_ranges), None, None, false),
            item("script_ghost", G::Helpers, setting!(overlays.script_ghost), None, None, false),
            item("script_ghost_last", G::Helpers, setting!(overlays.script_ghost_last), None, None, false),
            item("cubemaps", G::Helpers, Backing::Action(Action::ToggleCubemaps), None, None, false),
            item("bounds", G::Helpers, Backing::Action(Action::ToggleBoundsOverlay), None, None, false),
            OverlayItem {
                appears: Some(|s| !s.doc.selected_entity_ids().is_empty() || !s.doc.selection().objects.is_empty()),
                ..item(
                    "brush_centers",
                    G::Helpers,
                    setting!(helpers.show_brush_centers),
                    Some(Action::ToggleBrushCenters),
                    Some(true),
                    true,
                )
            },
            item("models", G::Geometry, setting!(view.show_models), Some(Action::ToggleModels), Some(true), true),
            item(
                "tool_textures",
                G::Geometry,
                setting!(view.show_tool_textures),
                Some(Action::ToggleToolTextures),
                Some(true),
                true,
            ),
            item(
                "info_overlays",
                G::Geometry,
                setting!(helpers.show_overlays),
                Some(Action::ToggleOverlays),
                Some(true),
                true,
            ),
            item("displacements", G::Geometry, Backing::Action(Action::ToggleDisplacements), None, Some(true), true),
            item("nodraw", G::Geometry, Backing::Action(Action::ToggleNodraw), None, None, true),
            item("detail_tint", G::Geometry, Backing::Action(Action::ToggleDetailTint), None, None, false),
            item(
                "collision_models",
                G::Geometry,
                Backing::Action(Action::ToggleCollisionModels),
                None,
                Some(false),
                false,
            ),
            item("grid", G::Grid, Backing::Action(Action::ToggleGrid), None, Some(true), true),
            OverlayItem {
                appears: Some(map_open),
                ..item("grid_1024", G::Grid, setting!(view.show_1024_grid), None, Some(true), true)
            },
            item("grid_3d", G::Grid, Backing::Action(Action::ToggleGrid3d), None, Some(false), true),
            OverlayItem {
                appears: Some(|s| s.settings.view.show_fps),
                ..item("fps", G::Grid, setting!(view.show_fps), None, Some(false), true)
            },
            item("view_info", G::Grid, Backing::Action(Action::ToggleViewInfo), None, None, false),
            item("real_dimensions", G::Grid, Backing::Action(Action::ToggleRealDimensions), None, Some(false), false),
            OverlayItem {
                appears: Some(|s| s.runtime.health.problems.iter().any(|p| p.code == "nodraw_sliver")),
                ..item("problem_faces", G::Diagnostics, setting!(overlays.problem_faces), None, Some(false), false)
            },
            item("invalid_brushes", G::Diagnostics, Backing::Action(Action::ToggleInvalidBrushes), None, None, false),
            item("sky_alignment", G::Diagnostics, setting!(sky_align.overlay), None, Some(false), false),
            item("nav_mesh", G::Diagnostics, Backing::Action(Action::ToggleNavMesh), None, Some(false), false),
            item("walkable", G::Diagnostics, Backing::Action(Action::ToggleWalkable), None, Some(false), false),
            item("pvs", G::Diagnostics, Backing::Action(Action::TogglePvs), None, Some(false), false),
            item(
                "cubemap_assignment",
                G::Diagnostics,
                Backing::Action(Action::ToggleCubemapAssignment),
                None,
                Some(false),
                false,
            ),
            item(
                "compiled_triangles",
                G::Diagnostics,
                Backing::Action(Action::ToggleCompiledTriangles),
                None,
                Some(false),
                false,
            ),
            item("perf_budget", G::Diagnostics, Backing::Action(Action::TogglePerfOverlay), None, Some(false), false),
            item("budget_heatmap", G::Diagnostics, setting!(budget.heat_view), None, Some(false), false),
            item("skybox_3d", G::Environment, Backing::Action(Action::ToggleSkybox3d), None, None, true),
            item("sky_in_place", G::Environment, Backing::Action(Action::ToggleSkyInPlace), None, Some(false), false),
            item("sky_preview", G::Environment, Backing::Action(Action::ToggleSkyPreview), None, None, false),
            item("fog_preview", G::Environment, Backing::Action(Action::ToggleFogPreview), None, None, false),
            item("entity_fx", G::Environment, Backing::Action(Action::ToggleEntityFx), None, Some(false), false),
            item("particles", G::Environment, Backing::Action(Action::ToggleParticles), None, Some(false), false),
            item(
                "contour_lines",
                G::Environment,
                Backing::Action(Action::ToggleContourLines),
                None,
                Some(false),
                false,
            ),
            item(
                "soundscapes",
                G::Environment,
                Backing::Action(Action::ToggleSoundscapeView),
                None,
                Some(false),
                false,
            ),
        ];
        v.retain(|i| match i.backing {
            Backing::Action(a) => a.is_ready(),
            Backing::Setting { .. } => true,
        });
        v
    })
}

type OnlyHook = (fn(&AppState) -> bool, fn(&mut AppState, bool));

fn only_hook() -> &'static parking_lot::RwLock<Option<OnlyHook>> {
    static HOOK: std::sync::OnceLock<parking_lot::RwLock<Option<OnlyHook>>> = std::sync::OnceLock::new();
    HOOK.get_or_init(Default::default)
}

/// Placeholder hook for the "Show only Hammer++ features" toggle of cseet-layout: that branch registers how
/// to read and switch it, and the Show / hide panel enables its checkbox (and lists only Hammer++ overlays
/// while it is on).
pub fn register_hammerpp_only(get: fn(&AppState) -> bool, set: fn(&mut AppState, bool)) {
    *only_hook().write() = Some((get, set));
}

pub fn hammerpp_only_hook() -> Option<OnlyHook> {
    *only_hook().read()
}

pub fn find(id: &str) -> Option<&'static OverlayItem> {
    items().iter().find(|i| i.id == id)
}

/// Set every overlay Hammer++ has an opinion on to the value Hammer++ starts with. Returns how many changed.
pub fn apply_hammerpp_defaults(state: &mut AppState) -> usize {
    let mut n = 0;
    for item in items() {
        if let Some(on) = item.hammerpp
            && item.is_on(state) != on
        {
            item.set(state, on);
            n += 1;
        }
    }
    n
}

/// Overlays that are on and whose content is on screen now, but whose first-open hint was not shown yet.
pub fn pending_hints(state: &AppState) -> Vec<&'static OverlayItem> {
    if state.settings.tour.no_hints {
        return Vec::new();
    }
    items()
        .iter()
        .filter(|i| i.appears.is_some() && !state.settings.tour.hints_seen.contains(i.id))
        .filter(|i| i.is_on(state) && i.appears.is_some_and(|f| f(state)))
        .collect()
}

pub const TR: TrTable = &[
    ("overlays.title", "What's on screen", "Ce qui est affiché"),
    ("overlays.menu", "Show / hide...", "Afficher / masquer..."),
    (
        "overlays.intro",
        "Every line, icon and helper the 2D and 3D views can draw. Untick what you don't need.",
        "Chaque ligne, icône et aide que les vues 2D et 3D peuvent dessiner. Décochez ce qui ne vous sert pas.",
    ),
    ("overlays.hammerpp_defaults", "Hammer++ defaults", "Réglages de Hammer++"),
    (
        "overlays.hammerpp_defaults_tip",
        "Show what Hammer++ shows when it starts and hide the Hammer Pro extras",
        "Afficher ce que Hammer++ affiche au démarrage et masquer les ajouts de Hammer Pro",
    ),
    ("overlays.hammerpp_only", "Show only Hammer++ features", "Seulement les fonctions de Hammer++"),
    (
        "overlays.hammerpp_only_tip",
        "Comes with the Hammer / Hammer++ layout presets",
        "Arrive avec les dispositions Hammer / Hammer++",
    ),
    ("overlays.filter", "Filter", "Filtrer"),
    ("overlays.no_hints", "No hints", "Pas d'astuces"),
    (
        "overlays.no_hints_tip",
        "Never show the small first-time hints about overlays",
        "Ne jamais afficher les petites astuces de première fois sur les overlays",
    ),
    ("overlays.reset_hints", "Show hints again", "Réafficher les astuces"),
    ("overlays.changed", "{0} overlays changed", "{0} overlays modifiés"),
    ("overlays.hammer_pro", "Hammer Pro", "Hammer Pro"),
    ("overlays.group.entities", "Entities and I/O", "Entités et E/S"),
    ("overlays.group.helpers", "Helpers and gizmos", "Aides et gizmos"),
    ("overlays.group.geometry", "Geometry and textures", "Géométrie et textures"),
    ("overlays.group.grid", "Grid and view info", "Grille et infos de vue"),
    ("overlays.group.diagnostics", "Diagnostics", "Diagnostics"),
    ("overlays.group.environment", "Environment and effects", "Environnement et effets"),
    ("overlays.io_lines", "I/O lines", "Lignes E/S"),
    (
        "overlays.io_lines.tip",
        "Arrows from the selected entity to the entities its outputs fire at",
        "Flèches de l'entité sélectionnée vers les entités visées par ses sorties",
    ),
    ("overlays.io_lines_all", "I/O lines of every entity", "Lignes E/S de toutes les entités"),
    (
        "overlays.io_lines_all.tip",
        "Draw the output arrows of all visible entities, not only the selected ones",
        "Dessiner les flèches de sortie de toutes les entités visibles, pas seulement celles sélectionnées",
    ),
    ("overlays.helper_lines", "Target and parent lines", "Lignes de cible et de parent"),
    (
        "overlays.helper_lines.tip",
        "Lines from the selected entity to its target, parent and other named entities",
        "Lignes de l'entité sélectionnée vers sa cible, son parent et les autres entités nommées",
    ),
    ("overlays.path_lines", "Path lines", "Lignes de chemins"),
    (
        "overlays.path_lines.tip",
        "Lines joining path_track, path_corner and rope nodes, for every visible path",
        "Lignes reliant les path_track, path_corner et nœuds de corde, pour tous les chemins visibles",
    ),
    ("overlays.point_entities", "Point entities", "Entités ponctuelles"),
    (
        "overlays.point_entities.tip",
        "Lights, spawns, logic and other entities without a brush",
        "Lumières, spawns, logique et autres entités sans brush",
    ),
    ("overlays.entity_names", "Entity labels in 2D", "Noms des entités en 2D"),
    (
        "overlays.entity_names.tip",
        "The class or name written next to entities in the 2D views",
        "La classe ou le nom écrit à côté des entités dans les vues 2D",
    ),
    ("overlays.ropes", "Ropes", "Cordes"),
    (
        "overlays.ropes.tip",
        "The sagging cable between move_rope and keyframe_rope",
        "Le câble entre move_rope et keyframe_rope",
    ),
    ("overlays.helpers", "Helpers", "Aides"),
    (
        "overlays.helpers.tip",
        "Master switch for entity helpers: arrows, cones, radii, handles",
        "Interrupteur général des aides d'entité : flèches, cônes, rayons, poignées",
    ),
    ("overlays.helpers_all", "Helpers of every entity", "Aides de toutes les entités"),
    (
        "overlays.helpers_all.tip",
        "Draw helpers for all visible entities instead of only the selected ones",
        "Dessiner les aides de toutes les entités visibles au lieu de la sélection seulement",
    ),
    ("overlays.editor_objects", "Sprites and editor icons", "Sprites et icônes d'éditeur"),
    (
        "overlays.editor_objects.tip",
        "The editor sprites of point entities (light bulbs, speakers, nodes)",
        "Les sprites d'éditeur des entités ponctuelles (ampoules, haut-parleurs, nodes)",
    ),
    ("overlays.entity_icons", "Entity icons", "Icônes des entités"),
    (
        "overlays.entity_icons.tip",
        "Small class icons drawn on entities",
        "Petites icônes de classe dessinées sur les entités",
    ),
    ("overlays.radius_spheres", "Light, sound and fade radii", "Rayons de lumière, de son et de fondu"),
    (
        "overlays.radius_spheres.tip",
        "Spheres for light falloff, sound radius and fade distances of the selected entity",
        "Sphères de portée de lumière, rayon sonore et distances de fondu de l'entité sélectionnée",
    ),
    ("overlays.npc_ranges", "NPC sight and condition distances", "Vue des PNJ et distances des conditions"),
    (
        "overlays.npc_ranges.tip",
        "Rings with a drag handle for the distances of the selected ai_script_conditions, the view cone of the selected NPC, and the test player",
        "Anneaux avec poignée pour les distances des ai_script_conditions sélectionnés, cône de vue du PNJ sélectionné et joueur de test",
    ),
    ("overlays.script_ghost", "Actor of the selected script", "Acteur du script sélectionné"),
    (
        "overlays.script_ghost.tip",
        "With a scripted_sequence selected: its NPC at the script, in the first frame of the action animation",
        "Avec un scripted_sequence sélectionné : son PNJ à l'endroit du script, dans la première image de l'animation",
    ),
    ("overlays.script_ghost_last", "Actor in the last frame", "Acteur dans la dernière image"),
    (
        "overlays.script_ghost_last.tip",
        "The actor of the selected script as the action animation ends, instead of as it begins",
        "L'acteur du script sélectionné à la fin de l'animation au lieu du début",
    ),
    ("overlays.cubemaps", "Cubemap gizmos", "Gizmos des cubemaps"),
    (
        "overlays.cubemaps.tip",
        "Reflective spheres showing what each env_cubemap captured",
        "Sphères réfléchissantes montrant ce que capture chaque env_cubemap",
    ),
    ("overlays.bounds", "Model and selection bounds", "Boîtes des modèles et de la sélection"),
    ("overlays.bounds.tip", "Bounding boxes with their size", "Boîtes englobantes avec leurs dimensions"),
    ("overlays.brush_centers", "Brush centers in 2D", "Centre des brushes en 2D"),
    (
        "overlays.brush_centers.tip",
        "The small cross at the middle of each brush in the 2D views",
        "La petite croix au milieu de chaque brush dans les vues 2D",
    ),
    ("overlays.models", "Models", "Modèles"),
    (
        "overlays.models.tip",
        "Prop models; off draws their box only",
        "Les modèles des props ; désactivé, seule leur boîte est dessinée",
    ),
    ("overlays.tool_textures", "Tool textures", "Textures outils"),
    (
        "overlays.tool_textures.tip",
        "Triggers, clips, hints and other tool brushes",
        "Triggers, clips, hints et autres brushes outils",
    ),
    ("overlays.info_overlays", "Overlays (decals)", "Overlays (décalcomanies)"),
    ("overlays.info_overlays.tip", "info_overlay decals on faces", "Les décalcomanies info_overlay sur les faces"),
    ("overlays.displacements", "Displacements", "Déplacements"),
    ("overlays.displacements.tip", "Displacement terrain surfaces", "Les surfaces de terrain en déplacement"),
    ("overlays.nodraw", "Nodraw faces", "Faces nodraw"),
    ("overlays.nodraw.tip", "Faces textured with nodraw", "Les faces texturées en nodraw"),
    ("overlays.detail_tint", "Detail brush tint", "Teinte des brushes détail"),
    (
        "overlays.detail_tint.tip",
        "Tints func_detail brushes so they stand out from world brushes",
        "Teinte les func_detail pour les distinguer des brushes du monde",
    ),
    ("overlays.collision_models", "Collision hulls", "Enveloppes de collision"),
    (
        "overlays.collision_models.tip",
        "The physics hull of props, drawn as a wire shape",
        "L'enveloppe physique des props, en fil de fer",
    ),
    ("overlays.grid", "2D grid", "Grille 2D"),
    ("overlays.grid.tip", "The editing grid of the 2D views", "La grille d'édition des vues 2D"),
    ("overlays.grid_1024", "1024 grid lines", "Lignes de grille 1024"),
    (
        "overlays.grid_1024.tip",
        "Brighter grid lines every 1024 units",
        "Lignes de grille plus visibles toutes les 1024 unités",
    ),
    ("overlays.grid_3d", "3D grid", "Grille 3D"),
    ("overlays.grid_3d.tip", "The grid drawn on the floor of the 3D view", "La grille dessinée au sol de la vue 3D"),
    ("overlays.fps", "FPS display", "Affichage des FPS"),
    (
        "overlays.fps.tip",
        "Frames per second in the corner of the 3D view",
        "Images par seconde dans le coin de la vue 3D",
    ),
    ("overlays.view_info", "View info", "Infos de vue"),
    (
        "overlays.view_info.tip",
        "Camera position, grid size and render mode in each view's corner",
        "Position de la caméra, taille de grille et mode de rendu dans le coin de chaque vue",
    ),
    ("overlays.real_dimensions", "Real-world dimensions", "Dimensions réelles"),
    (
        "overlays.real_dimensions.tip",
        "Sizes in metres and feet next to the selection",
        "Tailles en mètres et pieds à côté de la sélection",
    ),
    ("overlays.problem_faces", "Problem-face highlight", "Surlignage des faces à problème"),
    (
        "overlays.problem_faces.tip",
        "Pink faces: nodraw slivers found by the live checks (Problems window)",
        "Faces roses : bandes nodraw trouvées par les vérifications en direct (fenêtre Problèmes)",
    ),
    ("overlays.invalid_brushes", "Invalid brushes", "Brushes invalides"),
    (
        "overlays.invalid_brushes.tip",
        "Brushes that would fail to compile, drawn in red",
        "Les brushes qui échoueraient à la compilation, en rouge",
    ),
    ("overlays.nav_mesh", "Nav mesh", "Nav mesh"),
    (
        "overlays.nav_mesh.tip",
        "The walkable navigation mesh generated for NPCs and bots",
        "Le maillage de navigation généré pour les PNJ et bots",
    ),
    ("overlays.walkable", "Walkable slopes", "Pentes praticables"),
    (
        "overlays.walkable.tip",
        "Colors floors by whether a player can walk on them",
        "Colore les sols selon qu'un joueur peut y marcher",
    ),
    ("overlays.pvs", "Visibility (PVS)", "Visibilité (PVS)"),
    (
        "overlays.pvs.tip",
        "What the compiled map can see from the camera",
        "Ce que la map compilée voit depuis la caméra",
    ),
    ("overlays.cubemap_assignment", "Cubemap assignment", "Attribution des cubemaps"),
    (
        "overlays.cubemap_assignment.tip",
        "Colors faces by the cubemap they will reflect",
        "Colore les faces selon la cubemap qu'elles refléteront",
    ),
    ("overlays.perf_budget", "Performance budget", "Budget de performance"),
    ("overlays.perf_budget.tip", "Estimated in-game cost of the 3D camera view (triangles, props, draw calls, texture memory, lights, particles) against the thresholds in the settings", "Coût en jeu estimé de la vue de la caméra 3D (triangles, props, appels de dessin, mémoire de textures, lumières, particules) comparé aux seuils des paramètres"),
    ("overlays.budget_heatmap", "Performance heatmap", "Carte de chaleur des performances"),
    ("overlays.budget_heatmap.tip", "The 2D top view coloured by the estimated in-game cost of each spot (Map > Performance heatmap)", "La vue 2D de dessus colorée selon le coût en jeu estimé de chaque endroit (Carte > Carte de chaleur des performances)"),
    ("overlays.compiled_triangles", "Compiled triangles", "Triangles compilés"),
    (
        "overlays.compiled_triangles.tip",
        "The triangle split of the last compile",
        "Le découpage en triangles de la dernière compilation",
    ),
    ("overlays.sky_alignment", "Sky alignment marks", "Repères d'alignement du ciel"),
    (
        "overlays.sky_alignment.tip",
        "The map's edge coloured by how well the 3D skybox continues it, with steps, gaps and floating props (Map > Lighting > Sky alignment)",
        "Le bord de la map coloré selon son raccord avec la skybox 3D, avec marches, trous et props flottants (Map > Éclairage > Alignement du ciel)",
    ),
    ("overlays.sky_in_place", "3D skybox in place", "Skybox 3D en place"),
    (
        "overlays.sky_in_place.tip",
        "The 3D skybox at its real size around the map, tinted blue, so you can fly to the seam",
        "La skybox 3D à sa taille réelle autour de la map, teintée en bleu, pour voler jusqu'à la jonction",
    ),
    ("overlays.skybox_3d", "3D skybox", "Skybox 3D"),
    (
        "overlays.skybox_3d.tip",
        "The sky_camera area drawn around the map",
        "La zone sky_camera dessinée autour de la map",
    ),
    ("overlays.sky_preview", "Sky texture", "Texture du ciel"),
    (
        "overlays.sky_preview.tip",
        "The 2D skybox texture behind the 3D view",
        "La texture de skybox 2D derrière la vue 3D",
    ),
    ("overlays.fog_preview", "Fog preview", "Aperçu du brouillard"),
    (
        "overlays.fog_preview.tip",
        "env_fog_controller fog in the 3D view",
        "Le brouillard env_fog_controller dans la vue 3D",
    ),
    ("overlays.entity_fx", "Entity effects", "Effets d'entités"),
    (
        "overlays.entity_fx.tip",
        "Sprites, beams, smoke and other live entity effects",
        "Sprites, faisceaux, fumée et autres effets d'entités",
    ),
    ("overlays.particles", "Particles", "Particules"),
    (
        "overlays.particles.tip",
        "info_particle_system effects playing in the 3D view",
        "Les effets info_particle_system joués dans la vue 3D",
    ),
    ("overlays.contour_lines", "Contour lines", "Courbes de niveau"),
    ("overlays.contour_lines.tip", "Height lines drawn over terrain", "Lignes de hauteur sur le terrain"),
    ("overlays.soundscapes", "Soundscape areas", "Zones de soundscape"),
    ("overlays.soundscapes.tip", "The reach of env_soundscape entities", "La portée des entités env_soundscape"),
    (
        "overlays.hint",
        "These show {0}. Toggle: View > Show / hide > {1}",
        "Ceci montre : {0}. Activer/désactiver : Affichage > Afficher / masquer > {1}",
    ),
    ("overlays.hint_title", "What's this?", "Qu'est-ce que c'est ?"),
    ("overlays.hint_hide", "Hide it", "Le masquer"),
    ("overlays.hint_ok", "Got it", "Compris"),
    ("overlays.hint_open", "Show / hide...", "Afficher / masquer..."),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_has_unique_id_and_both_strings() {
        crate::i18n::register(TR);
        let mut ids = std::collections::HashSet::new();
        for item in items() {
            assert!(ids.insert(item.id), "duplicate {}", item.id);
            for key in [item.label_key(), item.tip_key()] {
                assert!(TR.iter().any(|(k, _, _)| *k == key), "missing {key}");
                assert!(crate::i18n::has_translation(&key, crate::i18n::Lang::Ru), "missing ru {key}");
            }
        }
        for g in OverlayGroup::ALL {
            assert!(items().iter().any(|i| i.group == g), "empty group {g:?}");
            assert!(crate::i18n::has_translation(g.label_key(), crate::i18n::Lang::Ru));
        }
        let problems = crate::i18n::lint_table(TR);
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn the_inventory_covers_what_isa_asked_for() {
        for id in [
            "io_lines",
            "helper_lines",
            "path_lines",
            "helpers",
            "editor_objects",
            "entity_icons",
            "radius_spheres",
            "cubemaps",
            "collision_models",
            "nav_mesh",
            "problem_faces",
            "grid",
            "grid_1024",
            "fps",
            "bounds",
            "tool_textures",
            "skybox_3d",
        ] {
            assert!(find(id).is_some(), "{id} missing");
        }
    }

    #[test]
    fn toggles_switch_and_hammerpp_defaults_apply() {
        let mut state = crate::testing::test_state();
        let io = find("io_lines").unwrap();
        assert!(io.is_on(&state));
        io.set(&mut state, false);
        assert!(!io.is_on(&state));
        assert_eq!(state.settings.helpers.connections, ConnectionsMode::Off);
        let fps = find("fps").unwrap();
        fps.set(&mut state, true);
        assert!(state.settings.view.show_fps);
        let path = find("path_lines").unwrap();
        path.set(&mut state, false);
        assert!(!state.settings.overlays.path_lines);
        state.settings.overlays.problem_faces = true;
        apply_hammerpp_defaults(&mut state);
        assert!(!state.settings.overlays.problem_faces);
        assert!(state.settings.overlays.path_lines);
        assert!(!state.settings.view.show_fps);
        assert_eq!(state.settings.helpers.connections, ConnectionsMode::Off);
        // Action-backed overlays are requested like a menu click.
        let grid3d = find("grid_3d").unwrap();
        state.requested_actions.clear();
        let was = grid3d.is_on(&state);
        grid3d.set(&mut state, !was);
        assert!(state.requested_actions.contains(&Action::ToggleGrid3d));
    }

    #[test]
    fn hints_wait_for_content_and_respect_no_hints() {
        let mut state = crate::testing::test_state();
        state.settings.view.show_fps = true;
        assert!(pending_hints(&state).iter().any(|i| i.id == "fps"));
        state.settings.tour.hints_seen.insert("fps".into());
        assert!(!pending_hints(&state).iter().any(|i| i.id == "fps"));
        state.settings.tour.hints_seen.clear();
        state.settings.tour.no_hints = true;
        assert!(pending_hints(&state).is_empty());
    }
}
