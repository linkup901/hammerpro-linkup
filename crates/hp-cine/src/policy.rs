//! Clean-capture rules: what a cinematic frame shows and hides. The map is never changed; the editor applies
//! these through its renderer visibility (game look, tool textures hidden, no icons, no grid, no selection,
//! no editor overlays).

/// What the cinematic capture hides.
pub const HIDDEN: &[&str] = &[
    "triggers and other brush entities drawn only with tool textures",
    "tool textures (nodraw, clip, playerclip, npcclip, skip, hint, trigger, areaportal, occluder, fog, origin, invisible, ladder, blocklight, blockbullets)",
    "entity icons and point entity boxes",
    "editor-only models (models/editor/*): light, cubemap, sound and path markers",
    "selection outlines and tint",
    "the 2D/3D grid",
    "health-check, budget and other editor overlays and debug text",
    "the player model and editor helper lines (connections, radii, cones)",
];

/// What it keeps.
pub const KEPT: &[&str] = &[
    "world brushes and visible brush entities",
    "displacements",
    "props (static, dynamic, physics) and their skins",
    "decals and overlays (info_overlay)",
    "ropes and cables",
    "water",
    "2D skybox and the 3D skybox",
    "fog (env_fog_controller)",
    "game sprites and glows (env_sprite, env_sun)",
];

/// Tool materials that stay visible in game.
const VISIBLE_TOOLS: &[&str] = &["tools/toolsblack", "tools/toolsblack_noportal", "tools/toolsskybox", "tools/toolsskybox2d"];

fn norm(m: &str) -> String {
    m.trim().replace('\\', "/").to_ascii_lowercase()
}

/// True for a material the game does not draw (tools/*, except black and skybox).
pub fn is_hidden_material(m: &str) -> bool {
    let m = norm(m);
    if VISIBLE_TOOLS.contains(&m.as_str()) {
        return false;
    }
    m.starts_with("tools/")
}

/// Brush entity classes the game never draws, whatever their textures.
pub fn is_invisible_brush_class(class: &str) -> bool {
    let c = class.trim().to_ascii_lowercase();
    c.starts_with("trigger_")
        || c.starts_with("func_areaportal")
        || matches!(
            c.as_str(),
            "func_occluder"
                | "func_viscluster"
                | "func_clip_vphysics"
                | "func_ladder"
                | "func_nav_blocker"
                | "func_vehicleclip"
                | "func_buyzone"
                | "func_bomb_target"
                | "func_hostage_rescue"
                | "env_bubbles"
                | "func_precipitation"
                | "func_dustmotes"
                | "func_dustcloud"
                | "func_smokevolume"
                | "game_zone_player"
                | "point_hurt"
        )
}

/// Point entity classes that only exist for the editor or the game logic (no visible part in game).
pub fn is_editor_only_point(class: &str) -> bool {
    let c = class.trim().to_ascii_lowercase();
    ["info_", "logic_", "path_", "point_", "ai_", "math_", "filter_", "game_", "scripted_", "light", "env_cubemap",
        "ambient_", "env_soundscape", "env_fog_controller", "env_tonemap_controller", "shadow_control",
        "color_correction", "sky_camera", "func_instance", "npc_maker", "aiscripted_", "keyframe_", "move_rope"]
        .iter()
        .any(|p| c.starts_with(p))
        && !c.starts_with("point_spotlight")
}

/// True when a brush entity would show in the capture although the game does not draw it: an invisible
/// class with a non-tool texture on any face (for the validation report).
pub fn leaks_into_capture(class: &str, materials: &[&str]) -> bool {
    is_invisible_brush_class(class) && materials.iter().any(|m| !is_hidden_material(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_materials() {
        for m in ["TOOLS/TOOLSNODRAW", "tools\\toolsclip", "tools/toolsskip", "tools/toolshint", "tools/toolstrigger",
            "tools/toolsplayerclip", "tools/toolsareaportal", "tools/toolsinvisible"] {
            assert!(is_hidden_material(m), "{m}");
        }
        for m in ["tools/toolsblack", "tools/toolsskybox", "nature/blendgrassdirt01", "concrete/concretefloor001a"] {
            assert!(!is_hidden_material(m), "{m}");
        }
    }

    #[test]
    fn classes() {
        assert!(is_invisible_brush_class("trigger_once"));
        assert!(is_invisible_brush_class("func_areaportalwindow"));
        assert!(!is_invisible_brush_class("func_detail"));
        assert!(!is_invisible_brush_class("func_brush"));
        assert!(is_editor_only_point("light_spot"));
        assert!(is_editor_only_point("env_cubemap"));
        assert!(is_editor_only_point("info_player_start"));
        assert!(!is_editor_only_point("prop_static"));
        assert!(!is_editor_only_point("env_sprite"));
        assert!(!is_editor_only_point("point_spotlight"));
        assert!(leaks_into_capture("trigger_multiple", &["tools/toolstrigger", "dev/dev_measuregeneric01"]));
        assert!(!leaks_into_capture("trigger_multiple", &["tools/toolstrigger"]));
        assert!(!leaks_into_capture("func_brush", &["dev/dev_measuregeneric01"]));
    }

    #[test]
    fn lists_are_not_empty() {
        assert!(HIDDEN.len() >= 6 && KEPT.len() >= 8);
    }
}
