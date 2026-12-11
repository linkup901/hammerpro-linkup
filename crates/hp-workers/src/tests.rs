use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

use hp_compile::{CompilePlan, Step, StepKind};

use crate::client::{self, Payload, RemoteError, RemoteEvent};
use crate::job::{JOB_DIR, JobFile, RemoteJob, SELF_EXE};
use crate::server::{self, ServerConfig};
use crate::{auth, with_default_port};

const PW: &str = "test-password-long-enough";

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hp-workers-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A worker on a free loopback port whose "compiler" does not exist (every step fails fast).
fn start_worker(name: &str) -> (SocketAddr, Arc<AtomicBool>, PathBuf) {
    let dir = scratch(name);
    let cfg = ServerConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        password: PW.into(),
        name: name.into(),
        slots: 2,
        cache_dir: dir.join("cache"),
        discoverable: false,
        exe: dir.join("no-such-compiler.exe"),
        gpu: None,
    };
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let s2 = Arc::clone(&stop);
    std::thread::spawn(move || {
        let _ = server::serve(cfg, s2, move |a| {
            let _ = tx.send(a);
        });
    });
    (rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap(), stop, dir)
}

fn job(id: &str, vmf: &[u8]) -> RemoteJob {
    let mut plan = CompilePlan::new(format!("{JOB_DIR}/work/m.vmf"));
    plan.steps.push(Step::new(StepKind::Bsp, SELF_EXE, vec!["--bspc".into(), format!("{JOB_DIR}/work/m")]));
    RemoteJob {
        id: id.into(),
        name: "m".into(),
        plan,
        files: vec![JobFile { path: "work/m.vmf".into(), size: vmf.len() as u64, sha256: auth::hex(&auth::sha256(vmf)) }],
        outputs: vec!["work/m.bsp".into()],
        auto_lighting: false,
    }
}

#[test]
fn default_ports() {
    assert_eq!(with_default_port("10.0.0.5"), "10.0.0.5:27960");
    assert_eq!(with_default_port("pc:1234"), "pc:1234");
    assert_eq!(with_default_port("[::1]:5"), "[::1]:5");
    assert_eq!(with_default_port("[::1]"), "[::1]:27960");
}

#[test]
fn the_password_is_checked_both_ways() {
    let _l = crate::guard::test_lock();
    let (addr, stop, _) = start_worker("pw");
    let (info, busy) = client::probe(&addr.to_string(), PW).expect("right password");
    assert_eq!(info.name, "pw");
    assert_eq!(info.slots, 2);
    assert_eq!(busy, 0);
    match client::probe(&addr.to_string(), "wrong-password-xxxxx") {
        Err(RemoteError::Refused(_)) => {}
        other => panic!("{other:?}"),
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[test]
fn a_job_uploads_runs_and_reports_and_the_cache_is_reused() {
    let _l = crate::guard::test_lock();
    let (addr, stop, dir) = start_worker("job");
    let vmf = b"versioninfo { }".to_vec();
    let out = dir.join("out");
    let cancel = AtomicBool::new(false);
    let mut events = Vec::new();
    let c = client::connect(&addr.to_string(), PW, std::time::Duration::from_secs(5)).unwrap();
    let r = c.run_job(&job("j1", &vmf), &[Payload::Bytes(vmf.clone())], &out, &cancel, &mut |e| events.push(e)).unwrap();
    assert!(!r.success, "the compiler does not exist");
    assert!(events.contains(&RemoteEvent::Uploading { files: 1, bytes: vmf.len() as u64 }));
    assert!(events.contains(&RemoteEvent::Started));
    assert!(r.outputs.iter().any(|(p, _)| p == "work/worker.log"), "the log always comes back");
    // Same content again: nothing to upload.
    let mut events = Vec::new();
    let c = client::connect(&addr.to_string(), PW, std::time::Duration::from_secs(5)).unwrap();
    let _ = c.run_job(&job("j2", &vmf), &[Payload::Bytes(vmf.clone())], &out, &cancel, &mut |e| events.push(e)).unwrap();
    assert!(events.contains(&RemoteEvent::Uploading { files: 0, bytes: 0 }));
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[test]
fn a_job_with_another_program_is_refused() {
    let _l = crate::guard::test_lock();
    let (addr, stop, dir) = start_worker("evil");
    let mut j = job("j3", b"x");
    j.plan.steps[0].exe = PathBuf::from("cmd.exe");
    let c = client::connect(&addr.to_string(), PW, std::time::Duration::from_secs(5)).unwrap();
    let r = c.run_job(&j, &[Payload::Bytes(b"x".to_vec())], &dir, &AtomicBool::new(false), &mut |_| {});
    assert!(matches!(r, Err(RemoteError::Refused(_))), "{r:?}");
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[test]
fn a_file_that_does_not_match_its_hash_is_refused() {
    let _l = crate::guard::test_lock();
    let (addr, stop, dir) = start_worker("hash");
    let j = job("j4", b"real content");
    let c = client::connect(&addr.to_string(), PW, std::time::Duration::from_secs(5)).unwrap();
    let r = c.run_job(&j, &[Payload::Bytes(b"other content".to_vec())], &dir, &AtomicBool::new(false), &mut |_| {});
    assert!(r.is_err(), "{r:?}");
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[test]
fn offline_only_stops_workers_and_clients() {
    let _l = crate::guard::test_lock();
    crate::guard::set_offline(true);
    let cfg = ServerConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        password: PW.into(),
        name: "off".into(),
        slots: 1,
        cache_dir: scratch("off"),
        discoverable: false,
        exe: PathBuf::from("x"),
        gpu: None,
    };
    assert!(server::serve(cfg, Arc::new(AtomicBool::new(true)), |_| {}).is_err());
    assert!(matches!(client::probe("127.0.0.1:9", PW), Err(RemoteError::Refused(_))));
    assert!(crate::discovery::discover(std::time::Duration::from_millis(10)).is_err());
    crate::guard::set_offline(false);
}

#[test]
fn stronger_machines_rank_higher() {
    let a = crate::WorkerInfo { cores: 32, ram_mb: 64_000, slots: 1, ..Default::default() };
    let b = crate::WorkerInfo { cores: 16, ram_mb: 64_000, slots: 1, ..Default::default() };
    let c = crate::WorkerInfo { cores: 32, ram_mb: 64_000, slots: 4, ..Default::default() };
    assert!(a.strength() > b.strength());
    assert!(b.strength() > c.strength(), "per slot");
}
