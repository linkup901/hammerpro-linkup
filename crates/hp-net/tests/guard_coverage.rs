//! Fails when a network entry point in the workspace skips the guard.
//!
//! Every non-test source file that uses a network primitive must call
//! `hp_net::guard(`. The known entry points must also name their `Entry`.

use std::path::{Path, PathBuf};

/// Calls that open sockets, listeners, relay endpoints, HTTP sessions or IPC
/// to an online service.
const PRIMITIVES: &[&str] = &[
    "TcpListener::bind",
    "TcpStream::connect",
    "UdpSocket::bind",
    "Endpoint::builder",
    "WinHttpOpen(",
    "WinHttpConnect(",
    "UnixStream::connect",
    "discord-ipc",
    "reqwest::",
    "ureq::",
    "hyper::",
    "tungstenite",
    "tokio::net::",
    "InternetOpen",
    "URLDownloadToFile",
];

/// Test-only modules (declared under `#[cfg(test)]`).
const TEST_FILES: &[&str] = &["tests.rs", "attacks.rs", "sessions.rs", "fuzz.rs", "bench.rs", "harness.rs"];

/// (file, entry) pairs that must call `hp_net::guard(hp_net::Entry::<entry>)`.
const ENTRY_POINTS: &[(&str, &str)] = &[
    ("hp-mcp/src/server.rs", "McpServer"),
    ("hp-mcp/src/bridge.rs", "McpBridge"),
    ("hp-collab/src/transport/host.rs", "CollabHost"),
    ("hp-collab/src/transport/guest.rs", "CollabJoin"),
    ("hp-collab/src/transport.rs", "CollabHost"),
    ("hp-collab/src/transport.rs", "CollabJoin"),
    ("hp-update/src/http.rs", "Update"),
    ("hp-ui-mapping/src/release/publish.rs", "Workshop"),
    ("hp-discord/src/transport.rs", "Discord"),
    ("hp-sniffer/src/query.rs", "ServerQuery"),
    ("hp-workers/src/server.rs", "WorkerServer"),
    ("hp-workers/src/client.rs", "WorkerClient"),
    ("hp-workers/src/discovery.rs", "WorkerDiscovery"),
];

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The file without its trailing `#[cfg(test)] mod tests { ... }` block.
fn production_part(text: &str) -> &str {
    let mut cut = text.len();
    for marker in ["#[cfg(test)]\nmod tests", "#[cfg(test)]\r\nmod tests"] {
        if let Some(i) = text.find(marker) {
            cut = cut.min(i);
        }
    }
    &text[..cut]
}

fn rel(p: &Path) -> String {
    p.strip_prefix(crates_dir()).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

#[test]
fn every_network_primitive_is_behind_the_guard() {
    let mut files = Vec::new();
    for krate in std::fs::read_dir(crates_dir()).unwrap().flatten() {
        if krate.file_name() == "hp-net" {
            continue;
        }
        rust_files(&krate.path().join("src"), &mut files);
    }
    assert!(files.len() > 100, "the scan found too few files: {}", files.len());
    let mut users = Vec::new();
    let mut missing = Vec::new();
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy();
        if TEST_FILES.contains(&name.as_ref()) || name.ends_with("_tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(f).unwrap();
        let code = production_part(&text);
        if let Some(p) = PRIMITIVES.iter().find(|p| code.contains(*p)) {
            users.push(rel(f));
            if !code.contains("hp_net::guard(") {
                missing.push(format!("{} uses {p} without hp_net::guard", rel(f)));
            }
        }
    }
    assert!(missing.is_empty(), "network entry points that skip the guard:\n{}", missing.join("\n"));
    for must in [
        "hp-mcp/src/server.rs",
        "hp-collab/src/transport/host.rs",
        "hp-update/src/http.rs",
        "hp-workers/src/server.rs",
        "hp-workers/src/client.rs",
        "hp-workers/src/discovery.rs",
    ] {
        assert!(users.contains(&must.to_owned()), "the scan no longer sees {must}: {users:?}");
    }
}

#[test]
fn known_entry_points_name_their_entry() {
    for (file, entry) in ENTRY_POINTS {
        let text = std::fs::read_to_string(crates_dir().join(file)).unwrap();
        let call = format!("hp_net::guard(hp_net::Entry::{entry})");
        assert!(production_part(&text).contains(&call), "{file} must call {call}");
    }
}

#[test]
fn the_guard_test_catches_a_skipped_entry_point() {
    let code = "fn open() { let l = std::net::TcpListener::bind((\"0.0.0.0\", 1)); }";
    assert!(PRIMITIVES.iter().any(|p| code.contains(p)) && !code.contains("hp_net::guard("));
}
