//! The Offline only switch for the compile workers: every listener, connection and discovery packet of this crate
//! asks `hp_net::guard` first (the call is at each entry point, so `hp-net`'s guard-coverage test sees it), and
//! Settings > Privacy and network's Offline only turns all of them off with the rest of Hammer Pro.

use hp_net::Blocked;

/// The guard's answer as this crate's errors: Err names what was refused.
pub fn check(answer: Result<(), Blocked>) -> Result<(), String> {
    answer.map_err(|b| {
        log::info!("workers: refused {} (offline only)", b.0.name());
        b.to_string()
    })
}

/// Turns Offline only mode on or off (the same process-wide switch as `hp_net::set_offline`).
pub fn set_offline(on: bool) {
    hp_net::set_offline(on);
}

pub fn is_offline() -> bool {
    hp_net::is_offline()
}

/// Serialises tests that flip the process-wide switch (the same lock as `hp_net`'s).
#[doc(hidden)]
pub fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    hp_net::test_lock()
}

#[cfg(test)]
mod tests {
    use hp_net::Entry;

    use super::*;

    #[test]
    fn offline_refuses_every_worker_entry() {
        let _l = test_lock();
        set_offline(true);
        for e in [Entry::WorkerServer, Entry::WorkerClient, Entry::WorkerDiscovery] {
            assert!(check(hp_net::guard(e)).is_err());
        }
        set_offline(false);
        assert!(check(hp_net::guard(Entry::WorkerClient)).is_ok());
    }
}
