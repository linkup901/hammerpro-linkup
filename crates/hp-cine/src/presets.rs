//! Shot presets (stage 8): editable starting points (Landscape, Exploration, Discovery, Environmental detail,
//! Aerial, Tension). A preset is a camera move relative to an anchor (a position and a yaw), a lens, timing,
//! and optional depth of field, motion blur and handheld settings. Presets live in the project, so they can
//! be edited and saved; the built-in ones are used when the project has none.

use glam::DVec3;
use serde::{Deserialize, Serialize};

use crate::dof::DofSettings;
use crate::motion::MotionBlur;
use crate::path::{Ease, Handheld, Interp, Keyframe, Shot};

/// A preset keyframe relative to the anchor: `offset` is (forward, left, up) in units, `turn` is degrees of yaw
/// added to the anchor's, `pitch` is absolute.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetKey {
    pub time: f64,
    pub offset: [f64; 3],
    pub turn: f64,
    pub pitch: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fov: Option<f64>,
    /// Focus distance in units (depth of field presets).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShotPreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub interpolation: Interp,
    pub ease: Ease,
    pub fov: f64,
    pub keys: Vec<PresetKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handheld: Option<Handheld>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dof: Option<DofSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub motion_blur: Option<MotionBlur>,
}

fn key(time: f64, offset: [f64; 3], turn: f64, pitch: f64) -> PresetKey {
    PresetKey { time, offset, turn, pitch, ..PresetKey::default() }
}

/// The built-in presets.
pub fn builtin() -> Vec<ShotPreset> {
    vec![
        ShotPreset {
            id: "landscape".into(),
            name: "Landscape".into(),
            description: "A slow, wide lateral drift that reveals the scenery.".into(),
            interpolation: Interp::CatmullRom,
            ease: Ease { ease_in: 0.2, ease_out: 0.2 },
            fov: 55.0,
            keys: vec![key(0.0, [0.0, 192.0, 0.0], -6.0, -2.0), key(8.0, [0.0, -192.0, 16.0], 6.0, -2.0)],
            motion_blur: Some(MotionBlur::default()),
            ..ShotPreset::default()
        },
        ShotPreset {
            id: "exploration".into(),
            name: "Exploration".into(),
            description: "A walking-height move forward with a light handheld sway.".into(),
            interpolation: Interp::CatmullRom,
            ease: Ease { ease_in: 0.1, ease_out: 0.15 },
            fov: 70.0,
            keys: vec![key(0.0, [0.0, 0.0, 0.0], 0.0, -4.0), key(3.0, [160.0, 24.0, 0.0], 8.0, -3.0), key(6.0, [320.0, 0.0, 0.0], 0.0, -2.0)],
            handheld: Some(Handheld { amplitude: 1.0, angle: 0.4, ..Handheld::default() }),
            ..ShotPreset::default()
        },
        ShotPreset {
            id: "discovery".into(),
            name: "Discovery".into(),
            description: "A push in with a slow tilt up and a focus pull onto the subject.".into(),
            interpolation: Interp::Bezier,
            ease: Ease { ease_in: 0.25, ease_out: 0.35 },
            fov: 50.0,
            keys: vec![
                PresetKey { focus: Some(96.0), ..key(0.0, [-256.0, 0.0, -24.0], 0.0, -12.0) },
                PresetKey { focus: Some(256.0), fov: Some(42.0), ..key(6.0, [-128.0, 0.0, 0.0], 0.0, 4.0) },
            ],
            dof: Some(DofSettings { f_stop: 2.0, ..DofSettings::default() }),
            ..ShotPreset::default()
        },
        ShotPreset {
            id: "environmental_detail".into(),
            name: "Environmental detail".into(),
            description: "A close, slow slide past a detail with a shallow depth of field.".into(),
            interpolation: Interp::Dolly,
            ease: Ease { ease_in: 0.3, ease_out: 0.3 },
            fov: 35.0,
            keys: vec![
                PresetKey { focus: Some(80.0), ..key(0.0, [0.0, 40.0, 0.0], -10.0, -10.0) },
                PresetKey { focus: Some(80.0), ..key(5.0, [0.0, -40.0, 0.0], 10.0, -10.0) },
            ],
            dof: Some(DofSettings { f_stop: 1.4, ..DofSettings::default() }),
            ..ShotPreset::default()
        },
        ShotPreset {
            id: "aerial".into(),
            name: "Aerial".into(),
            description: "A high crane rise and glide forward over the area.".into(),
            interpolation: Interp::Crane,
            ease: Ease { ease_in: 0.2, ease_out: 0.25 },
            fov: 60.0,
            keys: vec![key(0.0, [-384.0, 0.0, 256.0], 0.0, -25.0), key(10.0, [384.0, 0.0, 768.0], 15.0, -35.0)],
            motion_blur: Some(MotionBlur::default()),
            ..ShotPreset::default()
        },
        ShotPreset {
            id: "tension".into(),
            name: "Tension".into(),
            description: "A slow creeping push with a slight dutch roll and a nervous handheld.".into(),
            interpolation: Interp::Handheld,
            ease: Ease { ease_in: 0.05, ease_out: 0.05 },
            fov: 45.0,
            keys: vec![key(0.0, [-160.0, 0.0, 0.0], 0.0, -2.0), key(7.0, [-96.0, 0.0, 0.0], 0.0, 0.0)],
            handheld: Some(Handheld { amplitude: 0.8, angle: 0.9, frequency: 1.6, seed: 7 }),
            ..ShotPreset::default()
        },
    ]
}

/// The presets of a project, or the built-in ones.
pub fn of(project: &crate::CineProject) -> Vec<ShotPreset> {
    if project.presets.is_empty() { builtin() } else { project.presets.clone() }
}

impl ShotPreset {
    /// Fills a shot from the preset at `anchor` looking along `yaw` (degrees). Keeps the shot's id and name.
    pub fn apply(&self, shot: &mut Shot, anchor: DVec3, yaw: f64) {
        let y = yaw.to_radians();
        let fwd = DVec3::new(y.cos(), y.sin(), 0.0);
        let left = DVec3::new(-y.sin(), y.cos(), 0.0);
        shot.interpolation = self.interpolation;
        shot.ease = self.ease;
        shot.lens.fov = self.fov;
        shot.handheld = self.handheld.clone();
        shot.dof = self.dof.clone();
        shot.motion_blur = self.motion_blur.clone();
        shot.look.clear();
        shot.orbit = None;
        shot.preset = Some(self.id.clone());
        shot.keyframes = self
            .keys
            .iter()
            .map(|k| Keyframe {
                time: k.time,
                position: anchor + fwd * k.offset[0] + left * k.offset[1] + DVec3::Z * k.offset[2],
                rotation: Some([k.pitch, yaw + k.turn]),
                fov: k.fov,
                focus: k.focus,
                ..Keyframe::default()
            })
            .collect();
        shot.sort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_make_valid_shots() {
        let all = builtin();
        let ids: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["landscape", "exploration", "discovery", "environmental_detail", "aerial", "tension"]);
        for p in &all {
            let mut s = Shot::new("s", "s");
            p.apply(&mut s, DVec3::new(100.0, 200.0, 64.0), 90.0);
            assert!(s.problems().is_empty(), "{}: {:?}", p.id, s.problems());
            assert!(s.duration() > 0.0);
            let a = s.sample(s.duration() * 0.5);
            assert!(a.pos.is_finite());
        }
        // Offsets follow the anchor's yaw: forward at yaw 90 is +Y.
        let mut s = Shot::new("s", "s");
        all[1].apply(&mut s, DVec3::ZERO, 90.0);
        let last = s.keyframes.last().unwrap().position;
        assert!((last.y - 320.0).abs() < 1e-6 && last.x.abs() < 1e-6);
        // Round trip through JSON (editable in the project file).
        let json = serde_json::to_string(&all).unwrap();
        let back: Vec<ShotPreset> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, all);
    }
}
