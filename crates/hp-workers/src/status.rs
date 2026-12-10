//! What the settings window, the batch window and MCP show about the workers: one process-wide table.

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;

use crate::WorkerInfo;
use crate::client::{self, RemoteError};

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Not checked yet.
    Unknown,
    /// Answers and has a free slot.
    Online,
    /// Answers, every slot busy.
    Busy,
    /// Does not answer.
    Offline,
    /// Answers but refuses (password, protocol).
    Refused,
    /// Cloud machine being rented and set up.
    Starting,
    /// Off: Offline only mode, or the worker is disabled.
    Disabled,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct WorkerStatus {
    pub address: String,
    pub name: String,
    /// lan or cloud.
    pub kind: &'static str,
    pub state: State,
    pub info: Option<WorkerInfo>,
    pub busy: u32,
    /// The map it compiles now.
    pub current: Option<String>,
    pub jobs_done: u32,
    pub jobs_failed: u32,
    pub last_error: Option<String>,
}

impl WorkerStatus {
    fn new(address: &str, kind: &'static str) -> WorkerStatus {
        WorkerStatus {
            address: address.to_owned(),
            name: String::new(),
            kind,
            state: State::Unknown,
            info: None,
            busy: 0,
            current: None,
            jobs_done: 0,
            jobs_failed: 0,
            last_error: None,
        }
    }
}

static TABLE: Mutex<Vec<WorkerStatus>> = Mutex::new(Vec::new());

fn table() -> std::sync::MutexGuard<'static, Vec<WorkerStatus>> {
    TABLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Changes (or adds) the entry of `address`.
pub fn update(address: &str, kind: &'static str, f: impl FnOnce(&mut WorkerStatus)) {
    let mut t = table();
    let i = match t.iter().position(|w| w.address == address) {
        Some(i) => i,
        None => {
            t.push(WorkerStatus::new(address, kind));
            t.len() - 1
        }
    };
    f(&mut t[i]);
}

pub fn remove(address: &str) {
    table().retain(|w| w.address != address);
}

pub fn get(address: &str) -> Option<WorkerStatus> {
    table().iter().find(|w| w.address == address).cloned()
}

pub fn snapshot() -> Vec<WorkerStatus> {
    table().clone()
}

/// Checks one worker now and records the answer.
pub fn probe(address: &str, password: &str) -> WorkerStatus {
    let address = crate::with_default_port(address);
    let r = client::probe(&address, password);
    update(&address, "lan", |w| match r {
        Ok((info, busy)) => {
            w.name.clone_from(&info.name);
            w.state = if busy >= info.slots { State::Busy } else { State::Online };
            w.busy = busy;
            w.info = Some(info);
            w.last_error = None;
        }
        Err(RemoteError::Lost(e)) => {
            w.state = if crate::guard::is_offline() { State::Disabled } else { State::Offline };
            w.last_error = Some(e);
        }
        Err(RemoteError::Refused(e)) => {
            w.state = if crate::guard::is_offline() { State::Disabled } else { State::Refused };
            w.last_error = Some(e);
        }
    });
    get(&address).unwrap_or_else(|| WorkerStatus::new(&address, "lan"))
}

/// Checks several workers at the same time.
pub fn probe_all(addresses: &[String], password: &str) -> Vec<WorkerStatus> {
    std::thread::scope(|s| {
        let hs: Vec<_> = addresses.iter().map(|a| s.spawn(move || probe(a, password))).collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    })
}

/// How long a probe waits at most.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
