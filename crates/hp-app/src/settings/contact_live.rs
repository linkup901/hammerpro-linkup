//! CSEET Precision Placement: the settings of Contact Assist, the live mode (kept in `placement.contact`).

use hp_shape::contact::{ContactLevels, ShapeMode};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContactLiveSettings {
    /// Contact Assist: colours, contact area and distance while an object moves.
    pub enabled: bool,
    /// What counts as perfect contact, either side of 0 (units). The number shown stays the true distance.
    pub tolerance: f64,
    /// Gap (units) under which the remaining gap is small (yellow).
    pub almost: f64,
    /// Gap (units) under which an approaching surface is shown in blue.
    pub approach: f64,
    /// Depth (units) up to which an overlap is "penetrating"; deeper is "intersecting".
    pub deep: f64,
    /// Surfaces farther than this (units) are not reported.
    pub reach: f64,
    /// The measured geometry: a `ShapeMode` id ("auto", "bounding_box", "collision"...).
    pub mode: String,
    /// The distance beside the cursor.
    pub cursor_distance: bool,
    /// Receiving object see-through and the buried part solid red while they intersect.
    pub xray: bool,
    /// X-ray for a selection at rest too (else only during a drag).
    pub xray_at_rest: bool,
    /// Key held during a drag for magnetic contact snapping (an egui key name).
    pub magnet_key: String,
    /// Gap or depth (units) that the held key closes.
    pub magnet_distance: f64,
    /// The held key also turns the object to the surface it snaps to.
    pub magnet_align: bool,
    /// The contact camera window, and a second one at right angles to it.
    pub camera: bool,
    pub camera_second: bool,
    /// The projected landing place under a held object, and the key that moves the object there.
    pub projection: bool,
    pub project_key: String,
    /// Surface following: a dragged object stays on the surface it touches.
    pub follow: bool,
    pub follow_align: bool,
}

impl Default for ContactLiveSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            tolerance: 0.01,
            almost: 0.5,
            approach: 4.0,
            deep: 1.0,
            reach: 64.0,
            mode: "auto".to_owned(),
            cursor_distance: true,
            xray: true,
            xray_at_rest: false,
            magnet_key: "V".to_owned(),
            magnet_distance: 16.0,
            magnet_align: false,
            camera: false,
            camera_second: false,
            projection: false,
            project_key: "B".to_owned(),
            follow: false,
            follow_align: false,
        }
    }
}

fn clean(v: f64, lo: f64, hi: f64, default: f64) -> f64 {
    if v.is_finite() { v.clamp(lo, hi) } else { default }
}

impl ContactLiveSettings {
    pub const TOLERANCE_RANGE: std::ops::RangeInclusive<f64> = 0.001..=1.0;
    pub const APPROACH_RANGE: std::ops::RangeInclusive<f64> = 0.5..=256.0;
    pub const REACH_RANGE: std::ops::RangeInclusive<f64> = 1.0..=512.0;
    pub const MAGNET_RANGE: std::ops::RangeInclusive<f64> = 0.125..=256.0;

    pub fn tolerance(&self) -> f64 {
        clean(self.tolerance, *Self::TOLERANCE_RANGE.start(), *Self::TOLERANCE_RANGE.end(), 0.01)
    }

    /// The words and colours of the distances, in order whatever the file holds.
    pub fn levels(&self) -> ContactLevels {
        let tolerance = self.tolerance();
        let approach = clean(self.approach, *Self::APPROACH_RANGE.start(), *Self::APPROACH_RANGE.end(), 4.0);
        let approach = approach.max(tolerance);
        ContactLevels {
            tolerance,
            approach,
            almost: clean(self.almost, tolerance, approach, 0.5f64.clamp(tolerance, approach)),
            deep: clean(self.deep, tolerance, 256.0, 1.0),
        }
    }

    pub fn shape_mode(&self) -> ShapeMode {
        ShapeMode::from_id(&self.mode).unwrap_or_default()
    }

    pub fn set_shape_mode(&mut self, m: ShapeMode) {
        m.id().clone_into(&mut self.mode);
    }

    pub fn magnet_distance(&self) -> f64 {
        clean(self.magnet_distance, *Self::MAGNET_RANGE.start(), *Self::MAGNET_RANGE.end(), 16.0)
    }

    pub fn magnet_key(&self) -> egui::Key {
        egui::Key::from_name(self.magnet_key.trim()).unwrap_or(egui::Key::V)
    }

    pub fn project_key(&self) -> egui::Key {
        egui::Key::from_name(self.project_key.trim()).unwrap_or(egui::Key::B)
    }

    /// How far around the moving object receivers are searched.
    pub fn reach(&self) -> f64 {
        let reach = clean(self.reach, *Self::REACH_RANGE.start(), *Self::REACH_RANGE.end(), 64.0);
        reach.max(self.levels().approach).max(self.magnet_distance())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_cleaned_and_old_files_load() {
        let s: ContactLiveSettings = toml::from_str("approach = 4.0\nalmost = 50.0\nmagnet_key = \"nope\"\n").expect("ok");
        assert_eq!((s.levels().approach, s.levels().almost, s.magnet_key()), (4.0, 4.0, egui::Key::V));
        assert!(s.enabled && !s.follow);
        let s = ContactLiveSettings { magnet_distance: f64::NAN, magnet_key: "J".to_owned(), ..Default::default() };
        assert_eq!((s.magnet_distance(), s.magnet_key()), (16.0, egui::Key::J));
        let text = toml::to_string(&s).expect("write");
        assert!(toml::from_str::<ContactLiveSettings>(&text).is_ok());
    }
}
