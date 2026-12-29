use egui::Color32;

pub const CHANNEL_MASTER: Color32 = Color32::from_rgb(225, 225, 225);
pub const CHANNEL_RED: Color32 = Color32::from_rgb(240, 90, 90);
pub const CHANNEL_GREEN: Color32 = Color32::from_rgb(100, 215, 110);
pub const CHANNEL_BLUE: Color32 = Color32::from_rgb(100, 150, 245);

pub const PIN_COLOR: Color32 = Color32::from_rgb(240, 190, 70);
pub const PIN_FLOAT: Color32 = Color32::from_rgb(110, 205, 125);
pub const PIN_UV: Color32 = Color32::from_rgb(185, 125, 235);

pub const NODE_INPUT: Color32 = Color32::from_rgb(50, 98, 158);
pub const NODE_UV: Color32 = Color32::from_rgb(112, 74, 158);
pub const NODE_MATH: Color32 = Color32::from_rgb(46, 124, 92);
pub const NODE_COLOR: Color32 = Color32::from_rgb(176, 104, 44);
pub const NODE_FILTER: Color32 = Color32::from_rgb(40, 124, 146);
pub const NODE_PROCEDURAL: Color32 = Color32::from_rgb(158, 64, 76);
pub const NODE_CHANNELS: Color32 = Color32::from_rgb(150, 66, 124);
pub const NODE_OTHER: Color32 = Color32::from_rgb(70, 70, 70);

pub const TILE_GRID: Color32 = Color32::from_rgb(255, 200, 0);
pub const PREVIEW_BACKDROP: Color32 = Color32::from_rgb(23, 25, 31);
pub const CARVE: Color32 = Color32::from_rgb(255, 96, 64);
pub const WIND_GUST: Color32 = Color32::YELLOW;
pub const WIND_NORMAL: Color32 = Color32::from_rgb(255, 140, 40);

pub fn node_category(cat: &str) -> Color32 {
    match cat {
        "input" => NODE_INPUT,
        "uv" => NODE_UV,
        "math" => NODE_MATH,
        "color" => NODE_COLOR,
        "filter" => NODE_FILTER,
        "procedural" => NODE_PROCEDURAL,
        "channels" => NODE_CHANNELS,
        _ => NODE_OTHER,
    }
}

pub fn channel(i: usize) -> Color32 {
    match i {
        1 => CHANNEL_RED,
        2 => CHANNEL_GREEN,
        3 => CHANNEL_BLUE,
        _ => CHANNEL_MASTER,
    }
}

pub fn particle_gradient(c: [u8; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_are_distinct_and_hued() {
        let cats = ["input", "uv", "math", "color", "filter", "procedural", "channels"];
        for (i, a) in cats.iter().enumerate() {
            let ca = node_category(a);
            assert!(!(ca.r() == ca.g() && ca.g() == ca.b()), "{a} is hued");
            for b in &cats[i + 1..] {
                assert_ne!(ca, node_category(b), "{a} vs {b}");
            }
        }
    }

    #[test]
    fn channels_follow_rgb() {
        assert!(channel(1).r() > channel(1).g());
        assert!(channel(2).g() > channel(2).r());
        assert!(channel(3).b() > channel(3).r());
    }
}

/// Scene timeline: what the actors do, lights, and who sees the player.
pub const SCENE_WALK: Color32 = Color32::from_rgb(66, 134, 190);
pub const SCENE_RUN: Color32 = Color32::from_rgb(90, 180, 240);
pub const SCENE_TURN: Color32 = Color32::from_rgb(70, 160, 150);
pub const SCENE_PLAY: Color32 = Color32::from_rgb(214, 150, 62);
pub const SCENE_WAIT: Color32 = Color32::from_rgb(92, 84, 120);
pub const SCENE_LIGHT: Color32 = Color32::from_rgb(240, 214, 120);
pub const SCENE_SEEN: Color32 = Color32::from_rgb(90, 225, 120);
pub const SCENE_ALARM: Color32 = Color32::from_rgb(235, 84, 74);
/// Scene timeline: a door that is open, and one that moves.
pub const SCENE_DOOR: Color32 = Color32::from_rgb(176, 140, 100);
pub const SCENE_DOOR_MOVES: Color32 = Color32::from_rgb(232, 196, 150);
/// Scene timeline: when the game did it.
pub const SCENE_GAME: Color32 = Color32::from_rgb(255, 45, 160);

/// Cinematic workspace: picture and timeline content colours (paths, keys, tracks, music).
pub const CINE_PATH: Color32 = Color32::from_rgb(255, 184, 51);
pub const CINE_CAMERA: Color32 = Color32::from_rgb(255, 77, 77);
pub const CINE_TANGENT: Color32 = Color32::from_rgb(120, 200, 255);
pub const CINE_KEY_SELECTED: Color32 = Color32::from_rgb(255, 230, 120);
pub const CINE_SHOT_SELECTED: Color32 = Color32::from_rgb(200, 140, 40);
pub const CINE_SHOT_END: Color32 = Color32::from_rgb(90, 90, 140);
pub const CINE_ENV: Color32 = Color32::from_rgb(120, 220, 140);
pub const CINE_POSITION: Color32 = Color32::from_rgb(255, 196, 64);
pub const CINE_ROTATION: Color32 = Color32::from_rgb(120, 180, 255);
pub const CINE_FOV: Color32 = Color32::from_rgb(220, 120, 255);
pub const CINE_FOCUS: Color32 = Color32::from_rgb(255, 120, 150);
pub const CINE_WAVE: Color32 = Color32::from_rgb(70, 150, 190);
pub const CINE_CUE: Color32 = Color32::from_rgb(255, 200, 60);
pub const CINE_TITLE_SAFE: Color32 = Color32::from_rgba_unmultiplied_const(255, 220, 120, 70);
pub const CINE_ERROR: Color32 = Color32::from_rgb(255, 128, 128);
