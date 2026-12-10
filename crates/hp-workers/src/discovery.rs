//! LAN discovery by UDP broadcast. A worker bound to a LAN address answers `HPWORKER?1` with its name, port and
//! size; no secret is sent either way, and the main PC still needs the password to use what it finds.

use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::guard;
use crate::{DISCOVERY_PORT, WorkerInfo};

const ASK: &[u8] = b"HPWORKER?1";

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Found {
    /// host:port to connect to.
    pub address: String,
    pub name: String,
    pub cores: u32,
    pub ram_mb: u64,
    pub slots: u32,
    pub version: String,
}

/// Answers discovery broadcasts until `stop` (runs on the worker).
pub fn answer(port: u16, info: &WorkerInfo, stop: &AtomicBool) {
    if guard::check(hp_net::guard(hp_net::Entry::WorkerDiscovery)).is_err() {
        return;
    }
    let sock = match UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) {
        Ok(s) => s,
        Err(e) => {
            log::info!("worker: discovery off ({e}); add this worker by address");
            return;
        }
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
    let reply = serde_json::json!({
        "port": port, "name": info.name, "cores": info.cores, "ram_mb": info.ram_mb,
        "slots": info.slots, "version": info.version,
    })
    .to_string();
    let mut buf = [0u8; 64];
    while !stop.load(Ordering::Relaxed) {
        if let Ok((n, from)) = sock.recv_from(&mut buf)
            && &buf[..n] == ASK
        {
            let _ = sock.send_to(reply.as_bytes(), from);
        }
    }
}

/// Broadcasts on the LAN and collects the answers for `wait`.
pub fn discover(wait: Duration) -> Result<Vec<Found>, String> {
    guard::check(hp_net::guard(hp_net::Entry::WorkerDiscovery))?;
    let sock = UdpSocket::bind(("0.0.0.0", 0)).map_err(|e| e.to_string())?;
    sock.set_broadcast(true).map_err(|e| e.to_string())?;
    let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
    for to in [SocketAddr::from(([255, 255, 255, 255], DISCOVERY_PORT)), SocketAddr::from(([127, 0, 0, 1], DISCOVERY_PORT))] {
        let _ = sock.send_to(ASK, to);
    }
    let mut out: Vec<Found> = Vec::new();
    let t0 = Instant::now();
    let mut buf = [0u8; 2048];
    while t0.elapsed() < wait {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&buf[..n]) else { continue };
        let Some(port) = v["port"].as_u64().and_then(|p| u16::try_from(p).ok()) else { continue };
        let address = SocketAddr::new(from.ip(), port).to_string();
        if out.iter().any(|f| f.address == address) {
            continue;
        }
        let text = |k: &str| v[k].as_str().unwrap_or_default().chars().take(64).collect::<String>();
        out.push(Found {
            address,
            name: text("name"),
            cores: v["cores"].as_u64().and_then(|c| u32::try_from(c).ok()).unwrap_or(0),
            ram_mb: v["ram_mb"].as_u64().unwrap_or(0),
            slots: v["slots"].as_u64().and_then(|c| u32::try_from(c).ok()).unwrap_or(1),
            version: text("version"),
        });
    }
    Ok(out)
}
