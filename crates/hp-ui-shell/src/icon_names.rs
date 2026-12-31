//! The short names under the icons of the tool palette and the toolbar, and the texts of their hover box.
//! This is the only list of them: one entry per tool, action or toolbar item id. The names have 9 letters at
//! most, so that a button stays small; Russian is in `hp-app/src/i18n/ru.json` under the same keys.

use hp_app::AppState;
use hp_app::i18n::TrTable;

/// Longest short name, in letters.
pub const MAX_NAME: usize = 9;

/// Which editor a button comes from: the colour of its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Hammer,
    HammerPlusPlus,
    Cseet,
}

impl Origin {
    /// White, orange or light blue; darker on a light background.
    pub fn color(self, dark: bool) -> egui::Color32 {
        use egui::Color32 as C;
        match (self, dark) {
            (Origin::Hammer, true) => C::from_rgb(0xE3, 0xE8, 0xEC),
            (Origin::Hammer, false) => C::from_rgb(0x11, 0x11, 0x11),
            (Origin::HammerPlusPlus, true) => C::from_rgb(0xFF, 0xB8, 0x4D),
            (Origin::HammerPlusPlus, false) => C::from_rgb(0xA0, 0x4A, 0x00),
            (Origin::Cseet, true) => C::from_rgb(0x5F, 0xD3, 0xF3),
            (Origin::Cseet, false) => C::from_rgb(0x00, 0x61, 0x7F),
        }
    }

    /// The last line of the hover box; old Hammer needs none.
    pub fn line_key(self) -> Option<&'static str> {
        match self {
            Origin::Hammer => None,
            Origin::HammerPlusPlus => Some("shell.icon.from_hammerpp"),
            Origin::Cseet => Some("shell.icon.from_cseet"),
        }
    }
}

/// The texts of one icon, as translation keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconText {
    /// Action id (`tool_clip`, `save_map`) or toolbar item id (`props_2d`).
    pub id: &'static str,
    pub origin: Origin,
    pub name: &'static str,
    /// What it does, in one sentence.
    pub what: &'static str,
    /// How to use it. `{action_id}` stands for the shortcut that is bound now.
    pub how: Option<&'static str>,
}

pub fn text(id: &str) -> Option<&'static IconText> {
    ICONS.iter().find(|i| i.id == id)
}

/// Puts the bound shortcut (or the name of the action when it has none) in the place of `{action_id}`.
pub fn fill_shortcuts(text: &str, state: &AppState) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let Some((id, tail)) = after.split_once('}') else {
            out.push('{');
            rest = after;
            continue;
        };
        if let Some(action) = hp_app::Action::ALL.iter().copied().find(|a| a.id() == id) {
            match state.keys.shortcut(action) {
                Some(sc) => out.push_str(&hp_app::actions::shortcut_label(&sc)),
                None => out.push_str(action.label()),
            }
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

pub const ICONS: &[IconText] = &[
    IconText {
        id: "tool_select",
        origin: Origin::Hammer,
        name: "shell.icon.tool_select",
        what: "shell.icon.tool_select.what",
        how: Some("shell.icon.tool_select.how"),
    },
    IconText {
        id: "tool_camera",
        origin: Origin::Hammer,
        name: "shell.icon.tool_camera",
        what: "shell.icon.tool_camera.what",
        how: Some("shell.icon.tool_camera.how"),
    },
    IconText {
        id: "tool_entity",
        origin: Origin::Hammer,
        name: "shell.icon.tool_entity",
        what: "shell.icon.tool_entity.what",
        how: Some("shell.icon.tool_entity.how"),
    },
    IconText {
        id: "tool_block",
        origin: Origin::Hammer,
        name: "shell.icon.tool_block",
        what: "shell.icon.tool_block.what",
        how: Some("shell.icon.tool_block.how"),
    },
    IconText {
        id: "tool_texture",
        origin: Origin::Hammer,
        name: "shell.icon.tool_texture",
        what: "shell.icon.tool_texture.what",
        how: Some("shell.icon.tool_texture.how"),
    },
    IconText {
        id: "apply_current_texture",
        origin: Origin::Hammer,
        name: "shell.icon.apply_current_texture",
        what: "shell.icon.apply_current_texture.what",
        how: None,
    },
    IconText {
        id: "tool_decal",
        origin: Origin::Hammer,
        name: "shell.icon.tool_decal",
        what: "shell.icon.tool_decal.what",
        how: Some("shell.icon.tool_decal.how"),
    },
    IconText {
        id: "tool_overlay",
        origin: Origin::Hammer,
        name: "shell.icon.tool_overlay",
        what: "shell.icon.tool_overlay.what",
        how: Some("shell.icon.tool_overlay.how"),
    },
    IconText {
        id: "tool_clip",
        origin: Origin::Hammer,
        name: "shell.icon.tool_clip",
        what: "shell.icon.tool_clip.what",
        how: Some("shell.icon.tool_clip.how"),
    },
    IconText {
        id: "tool_vertex",
        origin: Origin::Hammer,
        name: "shell.icon.tool_vertex",
        what: "shell.icon.tool_vertex.what",
        how: Some("shell.icon.tool_vertex.how"),
    },
    IconText {
        id: "tool_displacement",
        origin: Origin::Hammer,
        name: "shell.icon.tool_displacement",
        what: "shell.icon.tool_displacement.what",
        how: Some("shell.icon.tool_displacement.how"),
    },
    IconText {
        id: "tool_path",
        origin: Origin::Hammer,
        name: "shell.icon.tool_path",
        what: "shell.icon.tool_path.what",
        how: Some("shell.icon.tool_path.how"),
    },
    IconText {
        id: "tool_cordon",
        origin: Origin::Hammer,
        name: "shell.icon.tool_cordon",
        what: "shell.icon.tool_cordon.what",
        how: Some("shell.icon.tool_cordon.how"),
    },
    IconText {
        id: "tool_polygon",
        origin: Origin::HammerPlusPlus,
        name: "shell.icon.tool_polygon",
        what: "shell.icon.tool_polygon.what",
        how: Some("shell.icon.tool_polygon.how"),
    },
    IconText {
        id: "tool_sprinkle",
        origin: Origin::HammerPlusPlus,
        name: "shell.icon.tool_sprinkle",
        what: "shell.icon.tool_sprinkle.what",
        how: Some("shell.icon.tool_sprinkle.how"),
    },
    IconText {
        id: "tool_physics",
        origin: Origin::HammerPlusPlus,
        name: "shell.icon.tool_physics",
        what: "shell.icon.tool_physics.what",
        how: Some("shell.icon.tool_physics.how"),
    },
    IconText {
        id: "tool_extrude",
        origin: Origin::Cseet,
        name: "shell.icon.tool_extrude",
        what: "shell.icon.tool_extrude.what",
        how: Some("shell.icon.tool_extrude.how"),
    },
    IconText {
        id: "tool_bevel",
        origin: Origin::Cseet,
        name: "shell.icon.tool_bevel",
        what: "shell.icon.tool_bevel.what",
        how: Some("shell.icon.tool_bevel.how"),
    },
    IconText {
        id: "tool_loop_cut",
        origin: Origin::Cseet,
        name: "shell.icon.tool_loop_cut",
        what: "shell.icon.tool_loop_cut.what",
        how: Some("shell.icon.tool_loop_cut.how"),
    },
    IconText {
        id: "tool_knife",
        origin: Origin::Cseet,
        name: "shell.icon.tool_knife",
        what: "shell.icon.tool_knife.what",
        how: Some("shell.icon.tool_knife.how"),
    },
    IconText {
        id: "tool_slice",
        origin: Origin::Cseet,
        name: "shell.icon.tool_slice",
        what: "shell.icon.tool_slice.what",
        how: Some("shell.icon.tool_slice.how"),
    },
    IconText {
        id: "tool_deform",
        origin: Origin::Cseet,
        name: "shell.icon.tool_deform",
        what: "shell.icon.tool_deform.what",
        how: Some("shell.icon.tool_deform.how"),
    },
    IconText {
        id: "tool_road",
        origin: Origin::Cseet,
        name: "shell.icon.tool_road",
        what: "shell.icon.tool_road.what",
        how: Some("shell.icon.tool_road.how"),
    },
    IconText {
        id: "tool_pipe",
        origin: Origin::Cseet,
        name: "shell.icon.tool_pipe",
        what: "shell.icon.tool_pipe.what",
        how: Some("shell.icon.tool_pipe.how"),
    },
    IconText {
        id: "tool_catwalk",
        origin: Origin::Cseet,
        name: "shell.icon.tool_catwalk",
        what: "shell.icon.tool_catwalk.what",
        how: Some("shell.icon.tool_catwalk.how"),
    },
    IconText {
        id: "tool_curve",
        origin: Origin::Cseet,
        name: "shell.icon.tool_curve",
        what: "shell.icon.tool_curve.what",
        how: Some("shell.icon.tool_curve.how"),
    },
    IconText {
        id: "tool_spline",
        origin: Origin::Cseet,
        name: "shell.icon.tool_spline",
        what: "shell.icon.tool_spline.what",
        how: Some("shell.icon.tool_spline.how"),
    },
    IconText {
        id: "tool_foliage",
        origin: Origin::Cseet,
        name: "shell.icon.tool_foliage",
        what: "shell.icon.tool_foliage.what",
        how: Some("shell.icon.tool_foliage.how"),
    },
    IconText {
        id: "tool_measure",
        origin: Origin::Cseet,
        name: "shell.icon.tool_measure",
        what: "shell.icon.tool_measure.what",
        how: Some("shell.icon.tool_measure.how"),
    },
    IconText {
        id: "brushes_to_prop",
        origin: Origin::Cseet,
        name: "shell.icon.brushes_to_prop",
        what: "shell.icon.brushes_to_prop.what",
        how: None,
    },
    IconText {
        id: "prop_to_brushes",
        origin: Origin::Cseet,
        name: "shell.icon.prop_to_brushes",
        what: "shell.icon.prop_to_brushes.what",
        how: None,
    },
    IconText {
        id: "send_to_blender",
        origin: Origin::Cseet,
        name: "shell.icon.send_to_blender",
        what: "shell.icon.send_to_blender.what",
        how: None,
    },
    IconText {
        id: "palette_isolate",
        origin: Origin::Cseet,
        name: "shell.icon.palette_isolate",
        what: "shell.icon.palette_isolate.what",
        how: None,
    },
    IconText {
        id: "new_map",
        origin: Origin::Hammer,
        name: "shell.icon.new_map",
        what: "shell.icon.new_map.what",
        how: None,
    },
    IconText {
        id: "open_map",
        origin: Origin::Hammer,
        name: "shell.icon.open_map",
        what: "shell.icon.open_map.what",
        how: None,
    },
    IconText {
        id: "save_map",
        origin: Origin::Hammer,
        name: "shell.icon.save_map",
        what: "shell.icon.save_map.what",
        how: None,
    },
    IconText { id: "undo", origin: Origin::Hammer, name: "shell.icon.undo", what: "shell.icon.undo.what", how: None },
    IconText { id: "redo", origin: Origin::Hammer, name: "shell.icon.redo", what: "shell.icon.redo.what", how: None },
    IconText { id: "cut", origin: Origin::Hammer, name: "shell.icon.cut", what: "shell.icon.cut.what", how: None },
    IconText { id: "copy", origin: Origin::Hammer, name: "shell.icon.copy", what: "shell.icon.copy.what", how: None },
    IconText {
        id: "paste",
        origin: Origin::Hammer,
        name: "shell.icon.paste",
        what: "shell.icon.paste.what",
        how: None,
    },
    IconText {
        id: "toggle_grid",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_grid",
        what: "shell.icon.toggle_grid.what",
        how: Some("shell.icon.toggle_grid.how"),
    },
    IconText {
        id: "toggle_grid_3d",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_grid_3d",
        what: "shell.icon.toggle_grid_3d.what",
        how: None,
    },
    IconText {
        id: "toggle_snap",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_snap",
        what: "shell.icon.toggle_snap.what",
        how: Some("shell.icon.toggle_snap.how"),
    },
    IconText {
        id: "carve",
        origin: Origin::Hammer,
        name: "shell.icon.carve",
        what: "shell.icon.carve.what",
        how: Some("shell.icon.carve.how"),
    },
    IconText {
        id: "group",
        origin: Origin::Hammer,
        name: "shell.icon.group",
        what: "shell.icon.group.what",
        how: None,
    },
    IconText {
        id: "ungroup",
        origin: Origin::Hammer,
        name: "shell.icon.ungroup",
        what: "shell.icon.ungroup.what",
        how: None,
    },
    IconText {
        id: "toggle_ignore_groups",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_ignore_groups",
        what: "shell.icon.toggle_ignore_groups.what",
        how: None,
    },
    IconText {
        id: "hide_selected",
        origin: Origin::Hammer,
        name: "shell.icon.hide_selected",
        what: "shell.icon.hide_selected.what",
        how: Some("shell.icon.hide_selected.how"),
    },
    IconText {
        id: "hide_unselected",
        origin: Origin::Hammer,
        name: "shell.icon.hide_unselected",
        what: "shell.icon.hide_unselected.what",
        how: Some("shell.icon.hide_unselected.how"),
    },
    IconText {
        id: "unhide_all",
        origin: Origin::Hammer,
        name: "shell.icon.unhide_all",
        what: "shell.icon.unhide_all.what",
        how: None,
    },
    IconText {
        id: "toggle_cordon",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_cordon",
        what: "shell.icon.toggle_cordon.what",
        how: None,
    },
    IconText {
        id: "toggle_radius_culling",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_radius_culling",
        what: "shell.icon.toggle_radius_culling.what",
        how: None,
    },
    IconText {
        id: "toggle_disp_mesh_2d",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_disp_mesh_2d",
        what: "shell.icon.toggle_disp_mesh_2d.what",
        how: None,
    },
    IconText {
        id: "toggle_disp_walkable",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_disp_walkable",
        what: "shell.icon.toggle_disp_walkable.what",
        how: None,
    },
    IconText {
        id: "toggle_nodraw",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_nodraw",
        what: "shell.icon.toggle_nodraw.what",
        how: None,
    },
    IconText {
        id: "toggle_collision_only",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_collision_only",
        what: "shell.icon.toggle_collision_only.what",
        how: None,
    },
    IconText {
        id: "toggle_texture_lock",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_texture_lock",
        what: "shell.icon.toggle_texture_lock.what",
        how: None,
    },
    IconText {
        id: "toggle_texture_scale_lock",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_texture_scale_lock",
        what: "shell.icon.toggle_texture_scale_lock.what",
        how: None,
    },
    IconText {
        id: "toggle_helpers",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_helpers",
        what: "shell.icon.toggle_helpers.what",
        how: None,
    },
    IconText {
        id: "toggle_models",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_models",
        what: "shell.icon.toggle_models.what",
        how: Some("shell.icon.toggle_models.how"),
    },
    IconText {
        id: "props_2d",
        origin: Origin::Hammer,
        name: "shell.icon.props_2d",
        what: "shell.icon.props_2d.what",
        how: Some("shell.icon.props_2d.how"),
    },
    IconText {
        id: "toggle_entity_names",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_entity_names",
        what: "shell.icon.toggle_entity_names.what",
        how: None,
    },
    IconText {
        id: "toggle_tool_textures",
        origin: Origin::Hammer,
        name: "shell.icon.toggle_tool_textures",
        what: "shell.icon.toggle_tool_textures.what",
        how: None,
    },
    IconText {
        id: "check_problems",
        origin: Origin::Hammer,
        name: "shell.icon.check_problems",
        what: "shell.icon.check_problems.what",
        how: Some("shell.icon.check_problems.how"),
    },
    IconText {
        id: "align_menu",
        origin: Origin::Hammer,
        name: "shell.icon.align_menu",
        what: "shell.icon.align_menu.what",
        how: Some("shell.icon.align_menu.how"),
    },
    IconText {
        id: "transform_dialog",
        origin: Origin::Hammer,
        name: "shell.icon.transform_dialog",
        what: "shell.icon.transform_dialog.what",
        how: None,
    },
    IconText {
        id: "toggle_skybox_3d",
        origin: Origin::HammerPlusPlus,
        name: "shell.icon.toggle_skybox_3d",
        what: "shell.icon.toggle_skybox_3d.what",
        how: None,
    },
    IconText {
        id: "toggle_fog_preview",
        origin: Origin::HammerPlusPlus,
        name: "shell.icon.toggle_fog_preview",
        what: "shell.icon.toggle_fog_preview.what",
        how: None,
    },
    IconText {
        id: "toggle_particles",
        origin: Origin::HammerPlusPlus,
        name: "shell.icon.toggle_particles",
        what: "shell.icon.toggle_particles.what",
        how: None,
    },
    IconText {
        id: "toggle_detail_preview",
        origin: Origin::HammerPlusPlus,
        name: "shell.icon.toggle_detail_preview",
        what: "shell.icon.toggle_detail_preview.what",
        how: None,
    },
    IconText {
        id: "toggle_editor_objects",
        origin: Origin::HammerPlusPlus,
        name: "shell.icon.toggle_editor_objects",
        what: "shell.icon.toggle_editor_objects.what",
        how: None,
    },
    IconText {
        id: "toggle_fog_volumes",
        origin: Origin::Cseet,
        name: "shell.icon.toggle_fog_volumes",
        what: "shell.icon.toggle_fog_volumes.what",
        how: None,
    },
    IconText {
        id: "simulate_ropes",
        origin: Origin::Cseet,
        name: "shell.icon.simulate_ropes",
        what: "shell.icon.simulate_ropes.what",
        how: None,
    },
    IconText {
        id: "primitive_stats",
        origin: Origin::Cseet,
        name: "shell.icon.primitive_stats",
        what: "shell.icon.primitive_stats.what",
        how: None,
    },
    IconText {
        id: "show_precision",
        origin: Origin::Cseet,
        name: "shell.icon.show_precision",
        what: "shell.icon.show_precision.what",
        how: Some("shell.icon.show_precision.how"),
    },
    IconText {
        id: "settle_floating",
        origin: Origin::Cseet,
        name: "shell.icon.settle_floating",
        what: "shell.icon.settle_floating.what",
        how: Some("shell.icon.settle_floating.how"),
    },
    IconText {
        id: "physics_placement",
        origin: Origin::Cseet,
        name: "shell.icon.physics_placement",
        what: "shell.icon.physics_placement.what",
        how: None,
    },
    IconText {
        id: "grid_manager",
        origin: Origin::Cseet,
        name: "shell.icon.grid_manager",
        what: "shell.icon.grid_manager.what",
        how: Some("shell.icon.grid_manager.how"),
    },
    IconText {
        id: "smart_seamless",
        origin: Origin::Cseet,
        name: "shell.icon.smart_seamless",
        what: "shell.icon.smart_seamless.what",
        how: None,
    },
    IconText {
        id: "disp_blend_heights",
        origin: Origin::Cseet,
        name: "shell.icon.disp_blend_heights",
        what: "shell.icon.disp_blend_heights.what",
        how: Some("shell.icon.disp_blend_heights.how"),
    },
    IconText {
        id: "disp_noise",
        origin: Origin::Cseet,
        name: "shell.icon.disp_noise",
        what: "shell.icon.disp_noise.what",
        how: None,
    },
    IconText {
        id: "disp_limit_slope",
        origin: Origin::Cseet,
        name: "shell.icon.disp_limit_slope",
        what: "shell.icon.disp_limit_slope.what",
        how: Some("shell.icon.disp_limit_slope.how"),
    },
    IconText {
        id: "disp_to_mesh",
        origin: Origin::Cseet,
        name: "shell.icon.disp_to_mesh",
        what: "shell.icon.disp_to_mesh.what",
        how: None,
    },
    IconText {
        id: "render_lit",
        origin: Origin::Cseet,
        name: "shell.icon.render_lit",
        what: "shell.icon.render_lit.what",
        how: Some("shell.icon.render_lit.how"),
    },
    IconText {
        id: "lighting_audit",
        origin: Origin::Cseet,
        name: "shell.icon.lighting_audit",
        what: "shell.icon.lighting_audit.what",
        how: None,
    },
    IconText {
        id: "show_cubemaps",
        origin: Origin::Cseet,
        name: "shell.icon.show_cubemaps",
        what: "shell.icon.show_cubemaps.what",
        how: None,
    },
    IconText {
        id: "color_correction_editor",
        origin: Origin::Cseet,
        name: "shell.icon.color_correction_editor",
        what: "shell.icon.color_correction_editor.what",
        how: None,
    },
    IconText {
        id: "toggle_player_view",
        origin: Origin::Cseet,
        name: "shell.icon.toggle_player_view",
        what: "shell.icon.toggle_player_view.what",
        how: Some("shell.icon.toggle_player_view.how"),
    },
    IconText {
        id: "scene_timeline",
        origin: Origin::Cseet,
        name: "shell.icon.scene_timeline",
        what: "shell.icon.scene_timeline.what",
        how: Some("shell.icon.scene_timeline.how"),
    },
    IconText {
        id: "toggle_test_player",
        origin: Origin::Cseet,
        name: "shell.icon.toggle_test_player",
        what: "shell.icon.toggle_test_player.what",
        how: Some("shell.icon.toggle_test_player.how"),
    },
    IconText {
        id: "show_cinematic",
        origin: Origin::Cseet,
        name: "shell.icon.show_cinematic",
        what: "shell.icon.show_cinematic.what",
        how: None,
    },
    IconText {
        id: "toggle_soundscape_view",
        origin: Origin::Cseet,
        name: "shell.icon.toggle_soundscape_view",
        what: "shell.icon.toggle_soundscape_view.what",
        how: None,
    },
    IconText {
        id: "show_budget",
        origin: Origin::Cseet,
        name: "shell.icon.show_budget",
        what: "shell.icon.show_budget.what",
        how: None,
    },
    IconText {
        id: "check_leaks",
        origin: Origin::Cseet,
        name: "shell.icon.check_leaks",
        what: "shell.icon.check_leaks.what",
        how: None,
    },
    IconText {
        id: "show_optimize",
        origin: Origin::Cseet,
        name: "shell.icon.show_optimize",
        what: "shell.icon.show_optimize.what",
        how: None,
    },
    IconText {
        id: "show_workshop",
        origin: Origin::Cseet,
        name: "shell.icon.show_workshop",
        what: "shell.icon.show_workshop.what",
        how: None,
    },
];

pub(crate) const TR: TrTable = &[
    ("shell.icon.from_hammerpp", "From Hammer++", "Vient de Hammer++"),
    ("shell.icon.from_cseet", "New in CSEET", "Nouveau dans CSEET"),
    ("shell.icon.tool_select", "Select", "Choisir"),
    (
        "shell.icon.tool_select.what",
        "Picks things. Click the picked thing again for the handles that rotate it.",
        "Choisit des objets. Cliquez encore sur l'objet choisi pour les poignées de rotation.",
    ),
    (
        "shell.icon.tool_select.how",
        "Drag to move it, or drag a box around many things. Ctrl adds more.",
        "Tirez pour le déplacer, ou tirez une boîte autour de plusieurs objets. Ctrl en ajoute.",
    ),
    ("shell.icon.tool_camera", "Camera", "Caméra"),
    (
        "shell.icon.tool_camera.what",
        "Places cameras in the map, so you can jump back to a spot.",
        "Place des caméras dans la map, pour revenir vite à un endroit.",
    ),
    (
        "shell.icon.tool_camera.how",
        "Drag in a 2D view: first the eye, then where it looks. Shift+drag adds one more. In 3D, drag to look around.",
        "Tirez dans une vue 2D : d'abord l'œil, puis où il regarde. Maj+tirer en ajoute une. En 3D, tirez pour regarder autour.",
    ),
    ("shell.icon.tool_entity", "Entity", "Entité"),
    (
        "shell.icon.tool_entity.what",
        "Places things that do something: lights, props, enemies, triggers.",
        "Place des choses qui font quelque chose : lumières, objets, ennemis, déclencheurs.",
    ),
    (
        "shell.icon.tool_entity.how",
        "Pick the class first, then click in a view.",
        "Choisissez d'abord la classe, puis cliquez dans une vue.",
    ),
    ("shell.icon.tool_block", "Block", "Bloc"),
    (
        "shell.icon.tool_block.what",
        "Makes walls, floors and other solid shapes.",
        "Fait des murs, des sols et d'autres formes pleines.",
    ),
    (
        "shell.icon.tool_block.how",
        "Drag a box in a 2D view, then press Enter. In 3D, drag on a surface, then set the height.",
        "Tirez une boîte dans une vue 2D, puis Entrée. En 3D, tirez sur une surface, puis réglez la hauteur.",
    ),
    ("shell.icon.tool_texture", "Texture", "Texture"),
    (
        "shell.icon.tool_texture.what",
        "Paints single faces and changes how the texture lies on them.",
        "Peint une face à la fois et règle la position de sa texture.",
    ),
    (
        "shell.icon.tool_texture.how",
        "Click a face in 3D to pick it and its texture. Right click paints a face with the current texture.",
        "Cliquez sur une face en 3D pour la choisir avec sa texture. Le clic droit peint une face avec la texture actuelle.",
    ),
    ("shell.icon.apply_current_texture", "Apply", "Appliquer"),
    (
        "shell.icon.apply_current_texture.what",
        "Puts the current texture on every brush or face you have selected.",
        "Met la texture actuelle sur tous les blocs ou faces choisis.",
    ),
    ("shell.icon.tool_decal", "Decal", "Décal"),
    (
        "shell.icon.tool_decal.what",
        "Sticks a flat picture on a wall, such as a stain or a sign.",
        "Colle une image plate sur un mur, comme une tache ou un panneau.",
    ),
    (
        "shell.icon.tool_decal.how",
        "Pick a decal texture, then click a face in the 3D view.",
        "Choisissez une texture de décal, puis cliquez sur une face dans la vue 3D.",
    ),
    ("shell.icon.tool_overlay", "Overlay", "Calque"),
    (
        "shell.icon.tool_overlay.what",
        "Like a decal, but you can move, turn and stretch it afterwards.",
        "Comme un décal, mais vous pouvez ensuite le bouger, le tourner et l'étirer.",
    ),
    (
        "shell.icon.tool_overlay.how",
        "Click a face in 3D. Then drag a corner, an edge or the round handle.",
        "Cliquez sur une face en 3D. Puis tirez un coin, un bord ou la poignée ronde.",
    ),
    ("shell.icon.tool_clip", "Clip", "Clip"),
    (
        "shell.icon.tool_clip.what",
        "Cuts the selected blocks in two along a line.",
        "Coupe en deux les blocs choisis, le long d'une ligne.",
    ),
    (
        "shell.icon.tool_clip.how",
        "Draw the line in a 2D view. Press the tool's key again to choose which side stays. Enter cuts.",
        "Tracez la ligne dans une vue 2D. Appuyez encore sur la touche de l'outil pour choisir le côté gardé. Entrée coupe.",
    ),
    ("shell.icon.tool_vertex", "Vertex", "Sommets"),
    (
        "shell.icon.tool_vertex.what",
        "Moves the corners and edges of a block one by one.",
        "Déplace un par un les coins et les bords d'un bloc.",
    ),
    (
        "shell.icon.tool_vertex.how",
        "Click a block, then drag a corner. A block must not get dents.",
        "Cliquez sur un bloc, puis tirez un coin. Un bloc ne doit pas avoir de creux.",
    ),
    ("shell.icon.tool_displacement", "Terrain", "Terrain"),
    (
        "shell.icon.tool_displacement.what",
        "Turns faces into ground (a displacement) that you shape with a brush. It also paints between two ground textures.",
        "Change des faces en terrain (displacement) à modeler au pinceau. Peint aussi entre deux textures de sol.",
    ),
    (
        "shell.icon.tool_displacement.how",
        "Select faces, press Create in the tool panel, then paint in 3D.",
        "Choisissez des faces, cliquez sur Créer dans le panneau, puis peignez en 3D.",
    ),
    ("shell.icon.tool_path", "Path", "Chemin"),
    (
        "shell.icon.tool_path.what",
        "Lays down a track of points for trains, cameras or patrols.",
        "Pose une suite de points pour des trains, des caméras ou des rondes.",
    ),
    (
        "shell.icon.tool_path.how",
        "Click the points one after another. Drag a point to move it.",
        "Cliquez les points l'un après l'autre. Tirez un point pour le bouger.",
    ),
    ("shell.icon.tool_cordon", "Cordon", "Cordon"),
    (
        "shell.icon.tool_cordon.what",
        "Sets a box, so only that part of the map is compiled, for quick tests.",
        "Pose une boîte : seule cette partie de la map est compilée, pour des tests rapides.",
    ),
    (
        "shell.icon.tool_cordon.how",
        "Drag the box in a 2D view. Switch cordons off for the final compile.",
        "Tirez la boîte dans une vue 2D. Désactivez les cordons pour la compilation finale.",
    ),
    ("shell.icon.tool_polygon", "Polygon", "Polygone"),
    (
        "shell.icon.tool_polygon.what",
        "Draws a block with an outline of your own, not only a box.",
        "Dessine un bloc avec votre propre contour, pas seulement une boîte.",
    ),
    (
        "shell.icon.tool_polygon.how",
        "Click the corners in a 2D view, then press Enter. The outline must not have dents.",
        "Cliquez les coins dans une vue 2D, puis Entrée. Le contour ne doit pas avoir de creux.",
    ),
    ("shell.icon.tool_sprinkle", "Sprinkle", "Semer"),
    (
        "shell.icon.tool_sprinkle.what",
        "Scatters many props at once, such as grass, rocks or trash.",
        "Sème beaucoup d'objets d'un coup : herbe, pierres ou déchets.",
    ),
    (
        "shell.icon.tool_sprinkle.how",
        "Pick a type, then drag over the ground. Ctrl+drag erases.",
        "Choisissez un type, puis tirez sur le sol. Ctrl+tirer efface.",
    ),
    ("shell.icon.tool_physics", "Physics", "Physique"),
    (
        "shell.icon.tool_physics.what",
        "Lets props fall and settle in the editor, so they lie naturally.",
        "Laisse tomber les objets dans l'éditeur, pour une pose naturelle.",
    ),
    (
        "shell.icon.tool_physics.how",
        "Space starts and pauses. Drag props with the mouse. Then press Keep positions.",
        "Espace lance et met en pause. Tirez les objets à la souris. Puis cliquez sur Garder les positions.",
    ),
    ("shell.icon.tool_extrude", "Extrude", "Extruder"),
    (
        "shell.icon.tool_extrude.what",
        "Draws a shape on a face, then pulls it out or cuts it in.",
        "Dessine une forme sur une face, puis la sort ou la creuse.",
    ),
    (
        "shell.icon.tool_extrude.how",
        "Click the corners on a face, close the shape, then drag out or in. Enter applies.",
        "Cliquez les coins sur une face, fermez la forme, puis tirez vers l'extérieur ou l'intérieur. Entrée applique.",
    ),
    ("shell.icon.tool_bevel", "Bevel", "Biseau"),
    (
        "shell.icon.tool_bevel.what",
        "Rounds or slopes off the sharp edges of a block.",
        "Arrondit ou casse les bords vifs d'un bloc.",
    ),
    (
        "shell.icon.tool_bevel.how",
        "Double click an edge, then move the mouse for the size and turn the wheel for the steps.",
        "Double-cliquez sur un bord, puis bougez la souris pour la taille et la molette pour les segments.",
    ),
    ("shell.icon.tool_loop_cut", "Loop cut", "Boucle"),
    (
        "shell.icon.tool_loop_cut.what",
        "Cuts all the way around a block, to add edges.",
        "Coupe tout autour d'un bloc, pour ajouter des bords.",
    ),
    (
        "shell.icon.tool_loop_cut.how",
        "Point at an edge to see the cut, turn the wheel for more cuts, then click.",
        "Pointez un bord pour voir la coupe, la molette en ajoute, puis cliquez.",
    ),
    ("shell.icon.tool_knife", "Knife", "Couteau"),
    (
        "shell.icon.tool_knife.what",
        "Cuts a block along a line that you draw on its face.",
        "Coupe un bloc le long d'une ligne tracée sur sa face.",
    ),
    (
        "shell.icon.tool_knife.how",
        "Click from edge to edge, then press Enter or double click.",
        "Cliquez d'un bord à l'autre, puis Entrée ou double-clic.",
    ),
    ("shell.icon.tool_slice", "Slice", "Tranches"),
    ("shell.icon.tool_slice.what", "Cuts blocks into equal pieces.", "Coupe des blocs en morceaux égaux."),
    (
        "shell.icon.tool_slice.how",
        "Select the blocks first. Turn the wheel for the number of pieces, then click.",
        "Choisissez d'abord les blocs. La molette règle le nombre de morceaux, puis cliquez.",
    ),
    ("shell.icon.tool_deform", "Bend", "Plier"),
    ("shell.icon.tool_deform.what", "Bends or twists a model.", "Courbe ou tord un modèle."),
    (
        "shell.icon.tool_deform.how",
        "Select one prop, then drag the square handle to bend it and the knob on the ring to twist it.",
        "Choisissez un objet, puis tirez la poignée carrée pour le courber et le bouton de l'anneau pour le tordre.",
    ),
    ("shell.icon.tool_road", "Road", "Route"),
    (
        "shell.icon.tool_road.what",
        "Draws a road that you can change again later.",
        "Dessine une route que vous pouvez changer plus tard.",
    ),
    (
        "shell.icon.tool_road.how",
        "Click the points in the top or 3D view, set the width and texture, then press Enter.",
        "Cliquez les points dans la vue du haut ou 3D, réglez la largeur et la texture, puis Entrée.",
    ),
    ("shell.icon.tool_pipe", "Pipe", "Tuyau"),
    ("shell.icon.tool_pipe.what", "Draws a pipe with round corners.", "Dessine un tuyau avec des coins ronds."),
    (
        "shell.icon.tool_pipe.how",
        "Click the corners, then press Enter. The bends are made for you.",
        "Cliquez les coins, puis Entrée. Les coudes se font tout seuls.",
    ),
    ("shell.icon.tool_catwalk", "Catwalk", "Passerel."),
    ("shell.icon.tool_catwalk.what", "Draws a walkway with railings.", "Dessine une passerelle avec des rambardes."),
    (
        "shell.icon.tool_catwalk.how",
        "Click the points, choose the style in the panel, then press Enter.",
        "Cliquez les points, choisissez le style dans le panneau, puis Entrée.",
    ),
    ("shell.icon.tool_curve", "Curve", "Courbe"),
    (
        "shell.icon.tool_curve.what",
        "Makes arches and curved walls from blocks.",
        "Fait des arches et des murs courbes avec des blocs.",
    ),
    (
        "shell.icon.tool_curve.how",
        "Click the points in a 2D view, press Enter, then set the pieces and the thickness.",
        "Cliquez les points dans une vue 2D, Entrée, puis réglez les morceaux et l'épaisseur.",
    ),
    ("shell.icon.tool_spline", "Spline", "Spline"),
    (
        "shell.icon.tool_spline.what",
        "Places models along a curved line, such as a fence or a cable.",
        "Place des modèles le long d'une courbe, comme une clôture ou un câble.",
    ),
    (
        "shell.icon.tool_spline.how",
        "Click the points, choose what to place, then press Enter.",
        "Cliquez les points, choisissez quoi placer, puis Entrée.",
    ),
    ("shell.icon.tool_foliage", "Foliage", "Végétal"),
    (
        "shell.icon.tool_foliage.what",
        "Paints plants and other models on the ground with a brush.",
        "Peint des plantes et d'autres modèles sur le sol au pinceau.",
    ),
    (
        "shell.icon.tool_foliage.how",
        "Drop models in the list, then drag over the ground. Shift+drag erases.",
        "Déposez des modèles dans la liste, puis tirez sur le sol. Maj+tirer efface.",
    ),
    ("shell.icon.tool_measure", "Measure", "Mesurer"),
    (
        "shell.icon.tool_measure.what",
        "Shows the distance between two points in units.",
        "Montre la distance entre deux points en unités.",
    ),
    (
        "shell.icon.tool_measure.how",
        "Drag from one point to the other. In 3D it goes from surface to surface.",
        "Tirez d'un point à l'autre. En 3D, il va d'une surface à l'autre.",
    ),
    ("shell.icon.brushes_to_prop", "To prop", "En modèle"),
    (
        "shell.icon.brushes_to_prop.what",
        "Turns the selected blocks into a model.",
        "Change les blocs choisis en modèle.",
    ),
    ("shell.icon.prop_to_brushes", "To block", "En blocs"),
    (
        "shell.icon.prop_to_brushes.what",
        "Turns the selected model back into blocks.",
        "Change le modèle choisi en blocs.",
    ),
    ("shell.icon.send_to_blender", "Blender", "Blender"),
    (
        "shell.icon.send_to_blender.what",
        "Sends the selected terrain, blocks or prop to Blender.",
        "Envoie vers Blender le terrain, les blocs ou l'objet choisis.",
    ),
    ("shell.icon.palette_isolate", "Isolate", "Isoler"),
    (
        "shell.icon.palette_isolate.what",
        "Shows only what you have selected. Click again to see everything.",
        "Montre seulement ce que vous avez choisi. Cliquez encore pour tout revoir.",
    ),
    ("shell.icon.new_map", "New", "Nouveau"),
    ("shell.icon.new_map.what", "Starts an empty map.", "Commence une map vide."),
    ("shell.icon.open_map", "Open", "Ouvrir"),
    ("shell.icon.open_map.what", "Opens a map from a file.", "Ouvre une map depuis un fichier."),
    ("shell.icon.save_map", "Save", "Sauver"),
    ("shell.icon.save_map.what", "Saves this map.", "Enregistre cette map."),
    ("shell.icon.undo", "Undo", "Annuler"),
    ("shell.icon.undo.what", "Takes back your last step.", "Annule votre dernière action."),
    ("shell.icon.redo", "Redo", "Refaire"),
    ("shell.icon.redo.what", "Does the step again that you took back.", "Refait l'action que vous avez annulée."),
    ("shell.icon.cut", "Cut", "Couper"),
    (
        "shell.icon.cut.what",
        "Removes the selection and keeps a copy to paste.",
        "Enlève la sélection et garde une copie à coller.",
    ),
    ("shell.icon.copy", "Copy", "Copier"),
    ("shell.icon.copy.what", "Copies the selection.", "Copie la sélection."),
    ("shell.icon.paste", "Paste", "Coller"),
    ("shell.icon.paste.what", "Puts the copy into the map.", "Met la copie dans la map."),
    ("shell.icon.toggle_grid", "Grid", "Grille"),
    (
        "shell.icon.toggle_grid.what",
        "Shows or hides the lines in the 2D views.",
        "Montre ou cache les lignes des vues 2D.",
    ),
    (
        "shell.icon.toggle_grid.how",
        "The number next to it is the size of one square. {grid_smaller} and {grid_larger} change it.",
        "Le nombre à côté est la taille d'un carré. {grid_smaller} et {grid_larger} la changent.",
    ),
    ("shell.icon.toggle_grid_3d", "3D grid", "Grille 3D"),
    (
        "shell.icon.toggle_grid_3d.what",
        "Draws the grid on the faces in the 3D view.",
        "Dessine la grille sur les faces dans la vue 3D.",
    ),
    ("shell.icon.toggle_snap", "Snap", "Aimanter"),
    (
        "shell.icon.toggle_snap.what",
        "Things you move or draw jump to the grid lines, so walls fit without gaps.",
        "Ce que vous bougez ou dessinez saute sur la grille : les murs se touchent sans trou.",
    ),
    (
        "shell.icon.toggle_snap.how",
        "Hold Alt to move freely for a moment.",
        "Tenez Alt pour bouger librement un instant.",
    ),
    ("shell.icon.carve", "Carve", "Creuser"),
    (
        "shell.icon.carve.what",
        "Cuts the shape of the selected block out of everything it touches.",
        "Enlève la forme du bloc choisi de tout ce qu'il touche.",
    ),
    (
        "shell.icon.carve.how",
        "It can leave messy pieces. The Clip tool is often better.",
        "Cela peut laisser des morceaux sales. L'outil Clip est souvent mieux.",
    ),
    ("shell.icon.group", "Group", "Grouper"),
    (
        "shell.icon.group.what",
        "Ties the selected things together, so one click picks them all.",
        "Attache les objets choisis ensemble : un clic les prend tous.",
    ),
    ("shell.icon.ungroup", "Ungroup", "Dégrouper"),
    ("shell.icon.ungroup.what", "Takes the group apart again.", "Défait le groupe."),
    ("shell.icon.toggle_ignore_groups", "Ign grp", "Sans grp"),
    (
        "shell.icon.toggle_ignore_groups.what",
        "Lets you pick one thing out of a group without taking the group apart.",
        "Permet de prendre un seul objet d'un groupe sans le défaire.",
    ),
    ("shell.icon.hide_selected", "Hide", "Cacher"),
    (
        "shell.icon.hide_selected.what",
        "Hides what you have selected, so you can see behind it.",
        "Cache ce que vous avez choisi, pour voir derrière.",
    ),
    ("shell.icon.hide_selected.how", "{unhide_all} shows it again.", "{unhide_all} le montre de nouveau."),
    ("shell.icon.hide_unselected", "Hide rest", "Cach.rest"),
    (
        "shell.icon.hide_unselected.what",
        "Hides everything except what you have selected.",
        "Cache tout sauf ce que vous avez choisi.",
    ),
    ("shell.icon.hide_unselected.how", "{unhide_all} shows it again.", "{unhide_all} le montre de nouveau."),
    ("shell.icon.unhide_all", "Show all", "Montrer"),
    (
        "shell.icon.unhide_all.what",
        "Shows everything you have hidden with Hide.",
        "Montre tout ce que vous avez caché.",
    ),
    ("shell.icon.toggle_cordon", "Cordons", "Cordons"),
    (
        "shell.icon.toggle_cordon.what",
        "Switches the cordon boxes on or off. On: only the part inside is shown and compiled.",
        "Active ou non les cordons. Activés : seule la partie dedans est montrée et compilée.",
    ),
    ("shell.icon.toggle_radius_culling", "Radius", "Rayon"),
    (
        "shell.icon.toggle_radius_culling.what",
        "Shows only what is near the camera in 3D. Faster in big maps.",
        "Montre en 3D seulement ce qui est près de la caméra. Plus rapide dans les grandes maps.",
    ),
    ("shell.icon.toggle_disp_mesh_2d", "2D ground", "Sol 2D"),
    (
        "shell.icon.toggle_disp_mesh_2d.what",
        "Shows the real shape of terrain in the 2D views.",
        "Montre la vraie forme du terrain dans les vues 2D.",
    ),
    ("shell.icon.toggle_disp_walkable", "Walkable", "Marchable"),
    (
        "shell.icon.toggle_disp_walkable.what",
        "Colours the terrain that is too steep to walk on.",
        "Colore le terrain trop raide pour marcher.",
    ),
    ("shell.icon.toggle_nodraw", "Nodraw", "Nodraw"),
    (
        "shell.icon.toggle_nodraw.what",
        "Shows or hides the faces that the game does not draw.",
        "Montre ou cache les faces que le jeu ne dessine pas.",
    ),
    ("shell.icon.toggle_collision_only", "Collision", "Collision"),
    (
        "shell.icon.toggle_collision_only.what",
        "Shows each model as the shape the player bumps into. An orange box: it has no such shape.",
        "Montre chaque modèle par la forme que le joueur touche. Boîte orange : il n'en a pas.",
    ),
    ("shell.icon.toggle_texture_lock", "Tex lock", "Verr. tex"),
    (
        "shell.icon.toggle_texture_lock.what",
        "Textures move along when you move a block.",
        "Les textures suivent quand vous bougez un bloc.",
    ),
    ("shell.icon.toggle_texture_scale_lock", "Scale lck", "Verr. éch"),
    (
        "shell.icon.toggle_texture_scale_lock.what",
        "Textures stretch along when you stretch a block.",
        "Les textures s'étirent avec le bloc.",
    ),
    ("shell.icon.toggle_helpers", "Helpers", "Aides"),
    (
        "shell.icon.toggle_helpers.what",
        "Shows the pictures and lines of lights, sounds and other entities.",
        "Montre les images et les lignes des lumières, sons et autres entités.",
    ),
    ("shell.icon.toggle_models", "Models", "Modèles"),
    (
        "shell.icon.toggle_models.what",
        "Shows props as real models in the 3D view.",
        "Montre les objets en vrais modèles dans la vue 3D.",
    ),
    (
        "shell.icon.toggle_models.how",
        "Off shows them as boxes, which is faster.",
        "Désactivé : des boîtes, ce qui est plus rapide.",
    ),
    ("shell.icon.props_2d", "2D mdls", "Mod. 2D"),
    (
        "shell.icon.props_2d.what",
        "Shows the outline of props in the 2D views.",
        "Montre le contour des objets dans les vues 2D.",
    ),
    (
        "shell.icon.props_2d.how",
        "Right click: only for the selected props.",
        "Clic droit : seulement pour les objets choisis.",
    ),
    ("shell.icon.toggle_entity_names", "Names", "Noms"),
    (
        "shell.icon.toggle_entity_names.what",
        "Shows the names of entities in the 2D views.",
        "Montre les noms des entités dans les vues 2D.",
    ),
    ("shell.icon.toggle_tool_textures", "Tool tex", "Tex outil"),
    (
        "shell.icon.toggle_tool_textures.what",
        "Shows the faces with tool textures, such as triggers and clips.",
        "Montre les faces avec des textures d'outil, comme les déclencheurs.",
    ),
    ("shell.icon.check_problems", "Problems", "Problèmes"),
    (
        "shell.icon.check_problems.what",
        "Lists mistakes in the map, and fixes many of them.",
        "Liste les erreurs de la map, et en répare beaucoup.",
    ),
    ("shell.icon.check_problems.how", "Double click one to go there.", "Double-cliquez sur une erreur pour y aller."),
    ("shell.icon.align_menu", "Align", "Aligner"),
    (
        "shell.icon.align_menu.what",
        "Lines up the selected things: left, right, top, bottom or middle.",
        "Aligne les objets choisis : gauche, droite, haut, bas ou milieu.",
    ),
    (
        "shell.icon.align_menu.how",
        "Left and right are those of the active 2D view.",
        "La gauche et la droite sont celles de la vue 2D active.",
    ),
    ("shell.icon.transform_dialog", "Exact", "Exact"),
    (
        "shell.icon.transform_dialog.what",
        "Moves, turns or scales the selection by numbers you type.",
        "Bouge, tourne ou agrandit la sélection avec des nombres.",
    ),
    ("shell.icon.toggle_skybox_3d", "3D sky", "Ciel 3D"),
    (
        "shell.icon.toggle_skybox_3d.what",
        "Shows the small 3D sky at full size around the map, as in the game.",
        "Montre le petit ciel 3D en grand autour de la map, comme en jeu.",
    ),
    ("shell.icon.toggle_fog_preview", "Fog", "Brume"),
    (
        "shell.icon.toggle_fog_preview.what",
        "Shows the fog of your map in the 3D view.",
        "Montre la brume de votre map dans la vue 3D.",
    ),
    ("shell.icon.toggle_particles", "Particle", "Particule"),
    (
        "shell.icon.toggle_particles.what",
        "Plays smoke, fire and other effects in the 3D view.",
        "Joue la fumée, le feu et d'autres effets dans la vue 3D.",
    ),
    ("shell.icon.toggle_detail_preview", "Grass", "Herbe"),
    (
        "shell.icon.toggle_detail_preview.what",
        "Shows the grass and small plants that grow on some textures.",
        "Montre l'herbe et les petites plantes de certaines textures.",
    ),
    ("shell.icon.toggle_editor_objects", "Ed. only", "Éditeur"),
    (
        "shell.icon.toggle_editor_objects.what",
        "Shows the things that are only in the editor, not in the game.",
        "Montre ce qui est seulement dans l'éditeur, pas dans le jeu.",
    ),
    ("shell.icon.toggle_fog_volumes", "Fog box", "Boîte br."),
    (
        "shell.icon.toggle_fog_volumes.what",
        "Shows fog volumes in the 3D view.",
        "Montre les volumes de brume dans la vue 3D.",
    ),
    ("shell.icon.simulate_ropes", "Ropes", "Cordes"),
    (
        "shell.icon.simulate_ropes.what",
        "Lets ropes and cables hang and swing as in the game.",
        "Les cordes et câbles pendent et bougent comme en jeu.",
    ),
    ("shell.icon.primitive_stats", "Counts", "Compteur"),
    (
        "shell.icon.primitive_stats.what",
        "Shows how much the map holds, and how much memory the editor uses.",
        "Montre ce que contient la map, et la mémoire de l'éditeur.",
    ),
    ("shell.icon.show_precision", "Contact", "Contact"),
    (
        "shell.icon.show_precision.what",
        "Finds props that float above the floor or stick into it, and closes the gap exactly.",
        "Trouve les objets qui flottent ou s'enfoncent, et ferme l'écart exactement.",
    ),
    (
        "shell.icon.show_precision.how",
        "Select a prop to see its gap. The panel has a button for each fix.",
        "Choisissez un objet pour voir son écart. Le panneau a un bouton pour chaque réparation.",
    ),
    ("shell.icon.settle_floating", "Drop", "Poser"),
    (
        "shell.icon.settle_floating.what",
        "Sets the selected props on the ground under them.",
        "Pose les objets choisis sur le sol en dessous.",
    ),
    (
        "shell.icon.settle_floating.how",
        "With nothing selected, it does this for all floating props in the map.",
        "Sans sélection, il le fait pour tous les objets qui flottent dans la map.",
    ),
    ("shell.icon.physics_placement", "Settle", "Tomber"),
    (
        "shell.icon.physics_placement.what",
        "Drops the selected props, so each one tips over and finds a natural resting place.",
        "Fait tomber les objets choisis : chacun bascule et trouve une pose naturelle.",
    ),
    ("shell.icon.grid_manager", "Grids", "Grilles"),
    (
        "shell.icon.grid_manager.what",
        "Keeps turned grids, for a building that does not stand straight on the map.",
        "Garde des grilles tournées, pour un bâtiment qui n'est pas droit sur la map.",
    ),
    (
        "shell.icon.grid_manager.how",
        "Select a face, then make a grid from it.",
        "Choisissez une face, puis faites-en une grille.",
    ),
    ("shell.icon.smart_seamless", "Seams", "Raccords"),
    (
        "shell.icon.smart_seamless.what",
        "Finds terrain pieces that do not join and sews them. It also breaks up ground where you see the texture repeat.",
        "Trouve les morceaux de terrain mal joints et les coud. Casse aussi la répétition visible des textures de sol.",
    ),
    ("shell.icon.disp_blend_heights", "Blend", "Fondre"),
    (
        "shell.icon.disp_blend_heights.what",
        "Makes the height of the selected terrain pieces flow into each other.",
        "Fond les hauteurs des morceaux de terrain choisis l'une dans l'autre.",
    ),
    (
        "shell.icon.disp_blend_heights.how",
        "Select terrain pieces that touch.",
        "Choisissez des morceaux de terrain qui se touchent.",
    ),
    ("shell.icon.disp_noise", "Noise", "Bruit"),
    (
        "shell.icon.disp_noise.what",
        "Adds small bumps to flat terrain, so it looks natural.",
        "Ajoute de petites bosses au terrain plat, pour un air naturel.",
    ),
    ("shell.icon.disp_limit_slope", "Slope", "Pente"),
    (
        "shell.icon.disp_limit_slope.what",
        "Makes steep ground gentle enough to walk on.",
        "Adoucit le sol trop raide pour qu'on puisse y marcher.",
    ),
    ("shell.icon.disp_limit_slope.how", "Select the terrain first.", "Choisissez d'abord le terrain."),
    ("shell.icon.disp_to_mesh", "To mesh", "En maille"),
    ("shell.icon.disp_to_mesh.what", "Turns the selected terrain into a model.", "Change le terrain choisi en modèle."),
    ("shell.icon.render_lit", "Lit view", "Vue lumi."),
    (
        "shell.icon.render_lit.what",
        "Shows lights and shadows without compiling.",
        "Montre les lumières et les ombres sans compiler.",
    ),
    (
        "shell.icon.render_lit.how",
        "Good for placing lights. The final compile looks a little different.",
        "Bien pour placer des lumières. La compilation finale est un peu différente.",
    ),
    ("shell.icon.lighting_audit", "Audit", "Audit"),
    (
        "shell.icon.lighting_audit.what",
        "Checks your lights for mistakes and shows what they cost.",
        "Cherche les erreurs de vos lumières et montre leur coût.",
    ),
    ("shell.icon.show_cubemaps", "Cubemap", "Cubemap"),
    (
        "shell.icon.show_cubemaps.what",
        "Suggests where to put cubemaps, which make reflections.",
        "Propose où mettre des cubemaps, qui font les reflets.",
    ),
    ("shell.icon.color_correction_editor", "Colour", "Couleur"),
    (
        "shell.icon.color_correction_editor.what",
        "Changes the colour mood of a whole area, like a photo filter.",
        "Change l'ambiance de couleur d'une zone, comme un filtre photo.",
    ),
    ("shell.icon.toggle_player_view", "Walk", "Marcher"),
    (
        "shell.icon.toggle_player_view.what",
        "Walk through your map like the player.",
        "Marchez dans votre map comme le joueur.",
    ),
    (
        "shell.icon.toggle_player_view.how",
        "Press the same key again to leave.",
        "Appuyez encore sur la même touche pour sortir.",
    ),
    ("shell.icon.scene_timeline", "Timeline", "Chrono"),
    (
        "shell.icon.scene_timeline.what",
        "Plays a scripted scene in the editor and shows who does what, and when.",
        "Joue une scène dans l'éditeur et montre qui fait quoi, et quand.",
    ),
    (
        "shell.icon.scene_timeline.how",
        "Pick what starts it, press Simulate, then Space.",
        "Choisissez ce qui la lance, cliquez sur Simuler, puis Espace.",
    ),
    ("shell.icon.toggle_test_player", "Test plr", "Test jou."),
    (
        "shell.icon.toggle_test_player.what",
        "Puts a stand-in for the player in the map and shows who would see him there.",
        "Met un faux joueur dans la map et montre qui le verrait là.",
    ),
    ("shell.icon.toggle_test_player.how", "Drag him by the disc at his feet.", "Tirez-le par le disque à ses pieds."),
    ("shell.icon.show_cinematic", "Cinema", "Cinéma"),
    (
        "shell.icon.show_cinematic.what",
        "Plans camera moves for trailers and renders them.",
        "Prépare des mouvements de caméra pour des bandes-annonces et les rend.",
    ),
    ("shell.icon.toggle_soundscape_view", "Sound", "Son"),
    (
        "shell.icon.toggle_soundscape_view.what",
        "Shows where each soundscape of your map can be heard.",
        "Montre où on entend chaque ambiance sonore de votre map.",
    ),
    ("shell.icon.show_budget", "Limits", "Limites"),
    (
        "shell.icon.show_budget.what",
        "Shows how full the map is, compared with what the engine allows.",
        "Montre si la map est pleine, par rapport à ce que le moteur permet.",
    ),
    ("shell.icon.check_leaks", "Leaks", "Fuites"),
    (
        "shell.icon.check_leaks.what",
        "Finds a hole to the outside, which stops the lighting from compiling, and draws the way to it.",
        "Trouve un trou vers l'extérieur, qui bloque la lumière à la compilation, et dessine le chemin.",
    ),
    ("shell.icon.show_optimize", "Optimize", "Optimiser"),
    (
        "shell.icon.show_optimize.what",
        "Suggests ways to make the map run faster.",
        "Propose comment rendre la map plus rapide.",
    ),
    ("shell.icon.show_workshop", "Workshop", "Workshop"),
    (
        "shell.icon.show_workshop.what",
        "Checks that a map is ready for the Steam Workshop.",
        "Vérifie qu'une map est prête pour le Workshop Steam.",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use hp_app::i18n::{Lang, has_translation, tr_in};

    #[test]
    fn names_are_short_and_translated() {
        crate::register_translations();
        for i in ICONS {
            for lang in Lang::ALL {
                for key in [Some(i.name), Some(i.what), i.how].into_iter().flatten() {
                    assert!(has_translation(key, lang), "{key} in {lang:?}");
                }
                let name = tr_in(i.name, lang);
                assert!((2..=MAX_NAME).contains(&name.chars().count()), "{lang:?} {name}");
            }
        }
        let mut ids: Vec<&str> = ICONS.iter().map(|i| i.id).collect();
        ids.sort_unstable();
        let all = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), all, "an icon is listed twice");
    }

    #[test]
    fn every_button_has_a_name() {
        use crate::tool_strip::PaletteItem;
        use crate::toolbar::{TABS, TOOLBAR, ToolbarItem, palette_items};
        for item in palette_items() {
            let id = match item {
                PaletteItem::Tool(t) => t.action().id(),
                PaletteItem::Action(a) => a.id(),
                PaletteItem::Isolate => hp_app::layout::PALETTE_ISOLATE,
                PaletteItem::Separator => continue,
            };
            assert!(text(id).is_some(), "{id}");
        }
        let bar = TOOLBAR.iter().flat_map(|g| g.items).chain(TABS.iter().flat_map(|t| t.items));
        for item in bar {
            if !matches!(item, ToolbarItem::GridSize | ToolbarItem::RenderMode | ToolbarItem::Compile) {
                assert!(text(item.id()).is_some(), "{}", item.id());
            }
        }
    }

    #[test]
    fn the_real_shortcut_is_named() {
        let _lang = hp_app::testing::lang_lock();
        let state = hp_app::testing::test_state();
        let key = state.keys.shortcut(hp_app::Action::UnhideAll).map(|s| hp_app::actions::shortcut_label(&s));
        assert_eq!(fill_shortcuts("{unhide_all} shows it", &state), format!("{} shows it", key.expect("bound")));
        assert_eq!(fill_shortcuts("no {nonsense}key {", &state), "no key {");
        for i in ICONS {
            for lang in [Lang::En, Lang::Fr, Lang::Ru] {
                let how = i.how.map_or("", |k| tr_in(k, lang));
                assert!(!fill_shortcuts(how, &state).contains(['{', '}']), "{how}");
            }
        }
    }
}
