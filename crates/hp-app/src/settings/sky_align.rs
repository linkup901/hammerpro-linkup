//! CSEET: the 3D skybox alignment check: "Sky in place", the alignment overlay and the Sky alignment window.

use serde::{Deserialize, Serialize};

pub const TOLERANCE_MIN: f32 = 1.0;
pub const TOLERANCE_MAX: f32 = 1024.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkyAlignSettings {
    /// Draw the 3D skybox scaled up in its real place around the map, with depth against the world.
    pub in_place: bool,
    /// Opacity of the sky drawn in place, 0.1 to 1.
    pub in_place_opacity: f32,
    /// Strength of the blue tint that tells the sky drawn in place from the world, 0 to 1.
    pub in_place_tint: f32,
    /// The alignment overlay stays on without the window.
    pub overlay: bool,
    /// Height difference at the map's edge that still counts as seamless, in world units.
    pub tolerance: f32,
    /// Check again by itself when the map changes while the window is open.
    pub live: bool,
    /// Seconds per stop of "Walk the edge".
    pub walk_seconds: f32,
    /// "Repair everything" also plants the new sky ground like the ground around it.
    pub plant: bool,
}

impl Default for SkyAlignSettings {
    fn default() -> Self {
        Self {
            in_place: false,
            in_place_opacity: 1.0,
            in_place_tint: 0.3,
            overlay: false,
            tolerance: 16.0,
            live: true,
            walk_seconds: 2.0,
            plant: false,
        }
    }
}

fn or(v: f32, default: f32) -> f32 {
    if v.is_finite() { v } else { default }
}

impl SkyAlignSettings {
    pub fn opacity(&self) -> f32 {
        or(self.in_place_opacity, 1.0).clamp(0.1, 1.0)
    }

    pub fn tint(&self) -> f32 {
        or(self.in_place_tint, 0.3).clamp(0.0, 1.0)
    }

    pub fn tolerance(&self) -> f64 {
        f64::from(or(self.tolerance, 16.0).clamp(TOLERANCE_MIN, TOLERANCE_MAX))
    }

    pub fn walk_seconds(&self) -> f64 {
        f64::from(or(self.walk_seconds, 2.0).clamp(0.5, 30.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_edited_values_stay_usable() {
        let s: SkyAlignSettings = toml::from_str("in_place = true\ntolerance = 1e9\nin_place_opacity = nan\n").expect("parse");
        assert!(s.in_place && !s.overlay && s.live);
        assert_eq!(s.tolerance(), f64::from(TOLERANCE_MAX));
        assert_eq!(s.opacity(), 1.0);
    }
}
