//! One manifest per rendered take: what was rendered, from which map, with which settings, into which files.

use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::path::Shot;
use crate::project::RenderSettings;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub format: u32,
    pub job_id: String,
    pub take: String,
    pub cseet_version: String,
    pub map_path: String,
    pub map_sha256: String,
    pub project_path: String,
    pub created_unix: u64,
    pub settings: RenderSettings,
    pub resolution: [u32; 2],
    /// Image area inside the frame `[x, y, w, h]` (letterbox bars outside it).
    pub active_area: [u32; 4],
    pub fps: u32,
    pub frames: u64,
    pub frame_pattern: String,
    /// The shots of the take with all their keyframes, as rendered.
    pub shots: Vec<Shot>,
    /// SHA-256 of each frame PNG, in order (proves two takes are identical).
    pub frame_sha256: Vec<String>,
    pub outputs: Vec<String>,
    pub frames_waited_for_assets: u64,
    pub frames_rendered_while_loading: u64,
    /// Frames whose renders never matched twice in a row within the settle limit.
    pub frames_unsettled: u64,
    pub follows_clock: Vec<String>,
    pub ignores_clock: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    Ok(sha256_hex(&bytes))
}

impl Manifest {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into())
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        std::fs::write(path, self.to_json()).map_err(|e| format!("writing {}: {e}", path.display()))
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let t = std::fs::read_to_string(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
        serde_json::from_str(&t).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// One hash over every frame hash: equal for identical takes.
    pub fn take_digest(&self) -> String {
        sha256_hex(self.frame_sha256.join("\n").as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_round_trip_and_digest() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let m = Manifest {
            format: crate::FORMAT_VERSION,
            job_id: "job1".into(),
            frames: 2,
            frame_sha256: vec![sha256_hex(b"1"), sha256_hex(b"2")],
            shots: vec![Shot::new("shot1", "a")],
            ..Manifest::default()
        };
        let dir = std::env::temp_dir().join(format!("hp-cine-man-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("m.json");
        m.save(&p).unwrap();
        let back = Manifest::load(&p).unwrap();
        assert_eq!(back, m);
        assert_eq!(back.take_digest(), m.take_digest());
        let other = Manifest { frame_sha256: vec![sha256_hex(b"1"), sha256_hex(b"3")], ..m.clone() };
        assert_ne!(other.take_digest(), m.take_digest());
        let _ = std::fs::remove_dir_all(dir);
    }
}
