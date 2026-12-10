//! CSEET network guard.
//!
//! Every place in Hammer Pro that opens a socket, a listener, an HTTP
//! request, a relay connection or starts a program whose only job is to talk
//! to the internet calls [`guard`] first. When the user turns on
//! *Offline only* (Settings > Privacy and network), [`set_offline`] flips one
//! process-wide switch and every entry point refuses to start.
//!
//! `tests/guard_coverage.rs` scans the workspace sources and fails when a file
//! uses a network primitive without calling `hp_net::guard`, so a new entry
//! point cannot skip the switch by accident.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static OFFLINE: AtomicBool = AtomicBool::new(false);
static BLOCKED: AtomicU64 = AtomicU64::new(0);

/// The network entry points of Hammer Pro.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Entry {
    /// The per-window MCP server (TCP listener on 127.0.0.1).
    McpServer,
    /// The `--mcp` stdio bridge that connects to a window's MCP server.
    McpBridge,
    /// Team Mapping host (iroh QUIC endpoint, relay or direct).
    CollabHost,
    /// Team Mapping guest.
    CollabJoin,
    /// GitHub release check and update download (WinHTTP).
    Update,
    /// Steam Workshop upload through gmpublish.
    Workshop,
    /// Discord Rich Presence (local IPC to the Discord client, which posts it online).
    Discord,
    /// Source server info query (A2S_INFO over UDP) used by the sniffer.
    ServerQuery,
    /// A compile worker listening for jobs (`hammerpro --worker`).
    WorkerServer,
    /// The main PC connecting to a compile worker.
    WorkerClient,
    /// Compile worker discovery on the LAN (UDP broadcast).
    WorkerDiscovery,
}

impl Entry {
    pub const ALL: [Entry; 11] = [
        Entry::McpServer,
        Entry::McpBridge,
        Entry::CollabHost,
        Entry::CollabJoin,
        Entry::Update,
        Entry::Workshop,
        Entry::Discord,
        Entry::ServerQuery,
        Entry::WorkerServer,
        Entry::WorkerClient,
        Entry::WorkerDiscovery,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Entry::McpServer => "MCP server",
            Entry::McpBridge => "MCP bridge",
            Entry::CollabHost => "Team Mapping host",
            Entry::CollabJoin => "Team Mapping join",
            Entry::Update => "update check",
            Entry::Workshop => "Workshop publish",
            Entry::Discord => "Discord presence",
            Entry::ServerQuery => "game server query",
            Entry::WorkerServer => "compile worker",
            Entry::WorkerClient => "compile workers",
            Entry::WorkerDiscovery => "worker discovery",
        }
    }
}

/// The error an entry point returns when Offline only mode is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blocked(pub Entry);

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is off: Offline only mode is on (Settings > Privacy and network)", self.0.name())
    }
}

impl std::error::Error for Blocked {}

impl From<Blocked> for std::io::Error {
    fn from(b: Blocked) -> Self {
        std::io::Error::new(std::io::ErrorKind::PermissionDenied, b.to_string())
    }
}

/// Turns Offline only mode on or off for the whole process.
pub fn set_offline(on: bool) {
    if OFFLINE.swap(on, Ordering::SeqCst) != on {
        log::info!("network guard: offline only {}", if on { "on" } else { "off" });
    }
}

pub fn is_offline() -> bool {
    OFFLINE.load(Ordering::SeqCst)
}

/// How many network attempts were refused since the program started.
pub fn blocked_count() -> u64 {
    BLOCKED.load(Ordering::Relaxed)
}

/// Asks the guard before opening a network connection or listener.
pub fn guard(entry: Entry) -> Result<(), Blocked> {
    if is_offline() {
        BLOCKED.fetch_add(1, Ordering::Relaxed);
        log::info!("network guard: refused {}", entry.name());
        Err(Blocked(entry))
    } else {
        Ok(())
    }
}

/// Serialises tests that flip the process-wide switch.
#[doc(hidden)]
pub fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_blocks_every_entry_and_online_allows_it() {
        let _l = test_lock();
        set_offline(false);
        for e in Entry::ALL {
            assert!(guard(e).is_ok());
        }
        set_offline(true);
        let before = blocked_count();
        for e in Entry::ALL {
            let err = guard(e).unwrap_err();
            assert!(err.to_string().contains("Offline only"));
            let io: std::io::Error = err.into();
            assert_eq!(io.kind(), std::io::ErrorKind::PermissionDenied);
        }
        assert_eq!(blocked_count() - before, Entry::ALL.len() as u64);
        set_offline(false);
    }
}
