//! CSEET: compile workers (Settings > Compile > Workers): this PC, other PCs of the network, cloud machines.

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

/// Rented machines (Vast.ai). The API key itself is never stored in the settings: only where it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudSettings {
    pub enabled: bool,
    /// File holding the Vast API key (one line). Kept outside the settings and outside any repository.
    pub api_key_file: Option<PathBuf>,
    /// SSH private key for the machines (its public key beside it with .pub).
    pub ssh_key_file: Option<PathBuf>,
    /// Spending cap per batch session, $.
    pub cap_usd: f64,
    /// Machines per batch session at most.
    pub max_machines: u32,
    /// Highest price per hour of one machine, $.
    pub max_dph: f64,
    pub min_reliability: f64,
    pub min_cores: u32,
    /// Two-letter country codes whose offers are ranked first (empty: any country).
    pub prefer_countries: Vec<String>,
    pub image: String,
    pub disk_gb: u32,
}

pub const CLOUD_DEFAULT_IMAGE: &str = "vastai/base-image:stock-ubuntu24.04-2026-11-20";

impl Default for CloudSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            api_key_file: None,
            ssh_key_file: None,
            cap_usd: 3.0,
            max_machines: 4,
            max_dph: 0.6,
            min_reliability: 0.98,
            min_cores: 8,
            prefer_countries: Vec::new(),
            image: CLOUD_DEFAULT_IMAGE.to_owned(),
            disk_gb: 16,
        }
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
    pub cloud: CloudSettings,
}

impl Default for WorkerSettings {
    fn default() -> Self {
        Self { use_this_pc: true, lan_enabled: false, lan: Vec::new(), password_file: None, cloud: CloudSettings::default() }
    }
}

impl WorkerSettings {
    /// True when a batch may use anything but this PC.
    pub fn any_remote(&self) -> bool {
        (self.lan_enabled && self.lan.iter().any(|w| w.enabled && !w.address.trim().is_empty())) || self.cloud.enabled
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
        assert!(w.use_this_pc && !w.lan_enabled && !w.cloud.enabled && !w.any_remote());
        assert_eq!(w.cloud.cap_usd, 3.0);
        assert_eq!(w.cloud.max_machines, 4);
    }

    #[test]
    fn old_settings_load() {
        let w: WorkerSettings = toml::from_str("lan_enabled = true\n[[lan]]\naddress = \"10.0.0.2\"\n").unwrap();
        assert!(w.any_remote());
        assert!(w.lan[0].enabled);
        assert_eq!(w.cloud, CloudSettings::default());
    }
}
