//! CSEET compile workers.
//!
//! A batch compile can use more machines than this PC: other PCs of the network that run `hammerpro --worker`,
//! and machines rented on Vast.ai for the length of one map. The unit of work is a whole map: the main PC prepares
//! the map (content staging, instances, the compile plan), sends the VMF and the content the compiler reads, the
//! worker runs the built-in compiler's geometry, visibility and lighting steps, and the BSP and the log come back.
//! Packing, copying into the game folder and building cubemaps stay on the main PC.
//!
//! - [`server`]: worker mode.
//! - [`client`]: the main PC's side of a job.
//! - [`proto`], [`auth`]: framing and the shared-password handshake (mutual proof, tagged frames).
//! - [`discovery`]: LAN discovery by UDP broadcast.
//! - [`vast`]: the Vast.ai backend (offers, estimate, rent, tunnel, destroy).
//! - [`status`]: what the UI and MCP show about the workers.
//! - [`guard`]: the Offline only hook.

pub mod auth;
pub mod client;
pub mod discovery;
pub mod guard;
pub mod job;
pub mod proto;
pub mod server;
pub mod ssh;
pub mod status;
pub mod vast;

use serde::{Deserialize, Serialize};

/// The worker port.
pub const DEFAULT_PORT: u16 = 27_960;
/// The LAN discovery port (UDP).
pub const DISCOVERY_PORT: u16 = 27_961;

/// What a worker is.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct WorkerInfo {
    pub name: String,
    pub version: String,
    pub os: String,
    pub cores: u32,
    pub ram_mb: u64,
    /// Jobs it runs at the same time.
    pub slots: u32,
}

impl WorkerInfo {
    pub fn local(name: &str, slots: u32) -> WorkerInfo {
        WorkerInfo {
            name: name.chars().take(64).collect(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            os: std::env::consts::OS.to_owned(),
            cores: std::thread::available_parallelism().map_or(1, |n| u32::try_from(n.get()).unwrap_or(1)),
            ram_mb: hp_compile::parallel::total_ram_mb(),
            slots: slots.max(1),
        }
    }

    /// How strong a machine is per job, to send the biggest maps to the strongest: cores per slot first, memory
    /// per slot as the tie break.
    pub fn strength(&self) -> u64 {
        let slots = u64::from(self.slots.max(1));
        u64::from(self.cores.max(1)) * 1_000_000 / slots + (self.ram_mb / slots).min(999_999)
    }
}

/// `host` or `host:port` (IPv6 in brackets) with the default port added when missing.
pub fn with_default_port(address: &str) -> String {
    let a = address.trim();
    let has_port = if a.starts_with('[') { a.contains("]:") } else { a.matches(':').count() == 1 };
    if has_port { a.to_owned() } else { format!("{a}:{DEFAULT_PORT}") }
}

/// A short name for this PC.
pub fn host_name() -> String {
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "worker".to_owned())
}

#[cfg(test)]
mod tests;
