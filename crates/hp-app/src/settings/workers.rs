//! CSEET: compile workers (Settings > Compile > Workers): this PC and other PCs of the network.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Another PC that runs `hammerpro --worker`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LanWorker {
    /// host or host:port (default port 27960).
    pub address: String,
    /// Shown name (the worker's own name once it answered).
    pub name: String,
    pub enabled: bool,
}

impl Default for LanWorker {
    fn default() -> Self {
        Self { address: String::new(), name: String::new(), enabled: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerSettings {
    /// Compile on this PC too (its Parallel jobs slots).
    pub use_this_pc: bool,
    /// Use the PCs of `lan`.
    pub lan_enabled: bool,
    pub lan: Vec<LanWorker>,
    /// The shared password file (default: worker_password.txt in Hammer Pro's settings folder, made on first use).
    pub password_file: Option<PathBuf>,
}

impl Default for WorkerSettings {
    fn default() -> Self {
        Self { use_this_pc: true, lan_enabled: false, lan: Vec::new(), password_file: None }
    }
}

impl WorkerSettings {
    /// True when a batch may use anything but this PC.
    pub fn any_remote(&self) -> bool {
        self.lan_enabled && self.lan.iter().any(|w| w.enabled && !w.address.trim().is_empty())
    }

    pub fn password_path(&self) -> PathBuf {
        self.password_file.clone().unwrap_or_else(|| super::Settings::config_dir().join("worker_password.txt"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_safe() {
        let w = WorkerSettings::default();
        assert!(w.use_this_pc && !w.lan_enabled && !w.any_remote());
    }

    #[test]
    fn old_settings_load() {
        let w: WorkerSettings = toml::from_str("lan_enabled = true\n[[lan]]\naddress = \"10.0.0.2\"\n").unwrap();
        assert!(w.any_remote());
        assert!(w.lan[0].enabled);
        // A [cloud] table left by an older build is ignored.
        let w: WorkerSettings = toml::from_str("[cloud]\nenabled = true\n").unwrap();
        assert!(!w.any_remote());
    }
}
