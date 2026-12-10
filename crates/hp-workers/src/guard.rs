//! Hook for the CSEET network guard.
//!
//! Branch `cseet-netsec` adds the `hp-net` crate: one process-wide *Offline only* switch that every network entry
//! point asks before it opens a socket (`hp_net::guard(Entry)`). That branch is not pushed yet, so the workers keep
//! the same shape here: every listener, connection, discovery packet, cloud API call and SSH session of this crate
//! calls [`check`] first, and [`set_offline`] turns all of them off.
//!
//! When `hp-net` lands: add `Entry::Workers` (and `Entry::Cloud`) to it, make [`check`] call
//! `hp_net::guard(...)`, make [`set_offline`]/[`is_offline`] forward to `hp_net`, and keep the call sites as they are.

use std::sync::atomic::{AtomicBool, Ordering};

static OFFLINE: AtomicBool = AtomicBool::new(false);

/// What is asking to use the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// A worker listening for jobs (`hammerpro --worker`).
    WorkerServer,
    /// The main PC connecting to a worker.
    WorkerClient,
    /// LAN discovery (UDP broadcast).
    Discovery,
    /// The Vast.ai API and the SSH sessions to rented machines.
    Cloud,
}

impl Use {
    pub fn name(self) -> &'static str {
        match self {
            Use::WorkerServer => "compile worker",
            Use::WorkerClient => "compile workers",
            Use::Discovery => "worker discovery",
            Use::Cloud => "cloud compile machines",
        }
    }
}

/// Turns Offline only mode on or off (forwarded from Settings > Privacy and network once `hp-net` exists).
pub fn set_offline(on: bool) {
    if OFFLINE.swap(on, Ordering::SeqCst) != on {
        log::info!("workers: offline only {}", if on { "on" } else { "off" });
    }
}

pub fn is_offline() -> bool {
    OFFLINE.load(Ordering::SeqCst)
}

/// Asks before using the network. Err: Offline only mode is on.
pub fn check(what: Use) -> Result<(), String> {
    if is_offline() {
        log::info!("workers: refused {} (offline only)", what.name());
        Err(format!("{} is off: Offline only mode is on", what.name()))
    } else {
        Ok(())
    }
}

#[doc(hidden)]
pub fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_refuses_every_use() {
        let _l = test_lock();
        set_offline(true);
        for u in [Use::WorkerServer, Use::WorkerClient, Use::Discovery, Use::Cloud] {
            assert!(check(u).is_err());
        }
        set_offline(false);
        assert!(check(Use::Cloud).is_ok());
    }
}
