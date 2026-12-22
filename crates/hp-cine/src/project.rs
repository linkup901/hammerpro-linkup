//! The cinematic project file (`<map>.cine.json` next to the map, or any path the user picks). Shots never go
//! into the VMF.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::path::Shot;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenderSettings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Output folder for takes (default: `<project folder>/renders`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_dir: Option<PathBuf>,
    /// ffmpeg executable (default: found on PATH).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ffmpeg: Option<PathBuf>,
    /// x264 quality (lower is better).
    pub crf: u32,
    /// Delete the PNG frames after a successful encode.
    pub delete_frames_after_encode: bool,
    /// Seconds to wait for models and materials to load before each frame.
    pub asset_wait_seconds: f64,
    /// Lit (lighting preview, default) or textured.
    pub lit: bool,
    /// Draw particle previews (they simulate on wall time, so takes with them do not repeat exactly).
    pub particles: bool,
    /// Each frame is rendered on successive editor frames until two renders match (up to this many renders;
    /// 1 turns settling off). Settled frames do not depend on what the editor was still finishing.
    pub settle_tries: u32,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 24,
            output_dir: None,
            ffmpeg: None,
            crf: 18,
            delete_frames_after_encode: false,
            asset_wait_seconds: 30.0,
            lit: true,
            particles: false,
            settle_tries: 8,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CineProject {
    pub format: u32,
    pub name: String,
    /// The map the shots were made for (informational: opening a project never opens a map).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub map: Option<PathBuf>,
    pub render: RenderSettings,
    pub shots: Vec<Shot>,
    /// Shot order for sequence renders (ids). Empty: the list order.
    pub sequence: Vec<String>,
    /// The free cinematic camera (captures without a shot).
    pub camera: Camera,
    /// Every render is a take (stage 7).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub takes: Vec<crate::production::Take>,
    /// The music track and its markers (stage 7).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub music: Option<crate::music::MusicTrack>,
    /// Edited shot presets (empty: the built-in ones).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub presets: Vec<crate::presets::ShotPreset>,
}

/// A free cinematic camera: position, pitch/yaw/roll (degrees, editor convention) and a lens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Camera {
    pub position: glam::DVec3,
    pub pitch: f64,
    pub yaw: f64,
    pub roll: f64,
    pub lens: crate::path::Lens,
}

impl Default for Camera {
    fn default() -> Self {
        Self { position: glam::DVec3::new(0.0, 0.0, 64.0), pitch: 0.0, yaw: 0.0, roll: 0.0, lens: crate::path::Lens::default() }
    }
}

impl Camera {
    pub fn pose(&self) -> crate::Pose {
        crate::Pose {
            pos: self.position,
            rot: crate::pose::from_pyr(self.pitch.clamp(-89.0, 89.0), self.yaw, self.roll),
            fov: self.lens.fov.clamp(1.0, 170.0),
        }
    }
}

impl Default for CineProject {
    fn default() -> Self {
        Self {
            format: crate::FORMAT_VERSION,
            name: "Untitled".into(),
            map: None,
            render: RenderSettings::default(),
            shots: Vec::new(),
            sequence: Vec::new(),
            camera: Camera::default(),
            takes: Vec::new(),
            music: None,
            presets: Vec::new(),
        }
    }
}

/// `<folder>/<map stem>.cine.json`.
pub fn default_path_for(map: &Path) -> PathBuf {
    let stem = map.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "untitled".into());
    map.with_file_name(format!("{stem}.cine.json"))
}

impl CineProject {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
        let mut p: CineProject = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if p.format > crate::FORMAT_VERSION {
            return Err(format!("{} was made by a newer CSEET (format {})", path.display(), p.format));
        }
        for s in &mut p.shots {
            s.sort();
        }
        Ok(p)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into())
    }

    /// Writes through a temporary file so a crash never leaves half a project.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, self.to_json()).map_err(|e| format!("writing {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("saving {}: {e}", path.display()))
    }

    pub fn shot(&self, id: &str) -> Option<&Shot> {
        self.shots.iter().find(|s| s.id == id)
    }

    pub fn shot_mut(&mut self, id: &str) -> Option<&mut Shot> {
        self.shots.iter_mut().find(|s| s.id == id)
    }

    /// A shot id not used yet (`shot1`, `shot2`...).
    pub fn new_shot_id(&self) -> String {
        (1..).map(|i| format!("shot{i}")).find(|id| self.shot(id).is_none()).unwrap_or_default()
    }

    /// Shots in sequence order.
    pub fn ordered(&self) -> Vec<&Shot> {
        if self.sequence.is_empty() {
            return self.shots.iter().collect();
        }
        self.sequence.iter().filter_map(|id| self.shot(id)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::{Interp, Keyframe};

    #[test]
    fn round_trip() {
        let mut p = CineProject { name: "demo".into(), map: Some("maps/a.vmf".into()), ..CineProject::default() };
        let mut s = Shot::new(p.new_shot_id(), "Dolly");
        s.interpolation = Interp::Dolly;
        s.keyframes.push(Keyframe { time: 2.0, position: glam::DVec3::new(1.0, 2.0, 3.0), ..Keyframe::default() });
        s.keyframes.push(Keyframe { time: 0.0, ..Keyframe::default() });
        p.shots.push(s);
        assert_eq!(p.new_shot_id(), "shot2");
        let dir = std::env::temp_dir().join(format!("hp-cine-test-{}", std::process::id()));
        let path = dir.join("a.cine.json");
        p.save(&path).unwrap();
        let back = CineProject::load(&path).unwrap();
        assert_eq!(back.shots[0].keyframes[0].time, 0.0, "loading sorts keyframes");
        assert_eq!(back.name, "demo");
        assert_eq!(back.shots[0].interpolation, Interp::Dolly);
        assert_eq!(default_path_for(Path::new("C:/m/bs2_forest.vmf")), Path::new("C:/m/bs2_forest.cine.json"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
