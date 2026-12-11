//! Worker mode (`hammerpro --worker`): waits for jobs, compiles them with the built-in compiler, sends the BSP and
//! the log back.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use hp_compile::CompileEvent;

use crate::auth::{self, Key};
use crate::guard;
use crate::job::{self, JobFile, RemoteJob};
use crate::proto::{self, Msg, PROTOCOL, Receiver, Sender, Side};
use crate::WorkerInfo;

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub bind: SocketAddr,
    pub password: String,
    pub name: String,
    /// Jobs run at the same time.
    pub slots: u32,
    /// Job folders and the file cache (by hash).
    pub cache_dir: PathBuf,
    /// Answer LAN discovery broadcasts (only when bound to an address other PCs can reach).
    pub discoverable: bool,
    /// The compiler: normally the running executable.
    pub exe: PathBuf,
    /// CSEET: this worker's GPU usable by wgpu (its name), for jobs whose lighting compiler is Auto.
    pub gpu: Option<String>,
}

impl ServerConfig {
    pub fn info(&self) -> WorkerInfo {
        WorkerInfo::local(&self.name, self.slots)
    }
}

/// Runs the worker until `stop` is set. Refuses to start in Offline only mode.
pub fn serve(mut cfg: ServerConfig, stop: Arc<AtomicBool>, ready: impl FnOnce(SocketAddr)) -> Result<(), String> {
    guard::check(hp_net::guard(hp_net::Entry::WorkerServer))?;
    // Job paths go to compiler processes that run in other folders: they must be absolute.
    cfg.cache_dir = std::path::absolute(&cfg.cache_dir).map_err(|e| format!("{}: {e}", cfg.cache_dir.display()))?;
    if cfg.password.trim().chars().count() < 12 {
        return Err("the worker password must have at least 12 characters".to_owned());
    }
    let listener = TcpListener::bind(cfg.bind).map_err(|e| format!("cannot listen on {}: {e}", cfg.bind))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    no_inherit(&listener);
    std::fs::create_dir_all(cfg.cache_dir.join("blobs")).map_err(|e| format!("{}: {e}", cfg.cache_dir.display()))?;
    std::fs::create_dir_all(cfg.cache_dir.join("jobs")).map_err(|e| format!("{}: {e}", cfg.cache_dir.display()))?;
    if cfg.discoverable && !addr.ip().is_loopback() {
        let info = cfg.info();
        let stop2 = Arc::clone(&stop);
        let _ = std::thread::Builder::new()
            .name("hp-worker-discovery".into())
            .spawn(move || crate::discovery::answer(addr.port(), &info, &stop2));
    }
    log::info!("worker: listening on {addr} ({} slot(s))", cfg.slots);
    ready(addr);
    let key = auth::password_key(&cfg.password);
    let cfg = Arc::new(cfg);
    let busy = Arc::new(AtomicU32::new(0));
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, peer)) => {
                let (cfg, busy, stop) = (Arc::clone(&cfg), Arc::clone(&busy), Arc::clone(&stop));
                let _ = std::thread::Builder::new().name("hp-worker-conn".into()).spawn(move || {
                    if let Err(e) = handle(stream, &cfg, &key, &busy, &stop) {
                        log::info!("worker: {peer}: {e}");
                    }
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => {
                log::warn!("worker: accept: {e}");
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
    Ok(())
}

fn handshake(tx: &mut Sender, rx: &mut Receiver, key: &Key, info: &WorkerInfo) -> Result<(), String> {
    let _ = rx.stream().set_read_timeout(Some(Duration::from_secs(20)));
    let (msg, _) = rx.recv().map_err(|e| e.to_string())?;
    let Msg::Hello { protocol, nonce } = msg else { return Err("expected hello".into()) };
    if protocol != PROTOCOL {
        let _ = tx.send(&Msg::Denied { reason: format!("protocol {protocol}, this worker speaks {PROTOCOL}") });
        return Err("protocol mismatch".into());
    }
    let cn = auth::unhex(&nonce).filter(|n| n.len() == 32).ok_or("bad nonce")?;
    let sn = auth::random_bytes::<32>();
    tx.send(&Msg::Challenge { protocol: PROTOCOL, nonce: auth::hex(&sn) }).map_err(|e| e.to_string())?;
    let (msg, _) = rx.recv().map_err(|e| e.to_string())?;
    let Msg::Auth { proof } = msg else { return Err("expected auth".into()) };
    let ok = auth::unhex(&proof).is_some_and(|p| auth::ct_eq(&p, &auth::client_proof(key, &cn, &sn)));
    if !ok {
        // Slow down password guessing.
        std::thread::sleep(Duration::from_secs(1));
        let _ = tx.send(&Msg::Denied { reason: "wrong password".into() });
        return Err("wrong password".into());
    }
    let session = auth::session_key(key, &cn, &sn);
    tx.send(&Msg::Welcome { proof: auth::hex(&auth::server_proof(key, &cn, &sn)), info: info.clone() })
        .map_err(|e| e.to_string())?;
    tx.set_key(session);
    rx.set_key(session);
    let _ = rx.stream().set_read_timeout(Some(Duration::from_secs(600)));
    Ok(())
}

#[cfg(windows)]
/// Compiler processes started for a job must not inherit the connection: if the worker dies, the main PC must see
/// the connection close at once, not when the last compiler process ends.
fn no_inherit<S: std::os::windows::io::AsRawSocket>(s: &S) {
    use windows_sys::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation};
    // SAFETY: a valid socket handle owned by s for the length of the call.
    unsafe {
        SetHandleInformation(s.as_raw_socket() as HANDLE, HANDLE_FLAG_INHERIT, 0);
    }
}

fn handle(stream: TcpStream, cfg: &ServerConfig, key: &Key, busy: &AtomicU32, stop: &AtomicBool) -> Result<(), String> {
    #[cfg(windows)]
    no_inherit(&stream);
    let _ = stream.set_nonblocking(false);
    let (mut tx, mut rx) = proto::split(stream, Side::Worker).map_err(|e| e.to_string())?;
    handshake(&mut tx, &mut rx, key, &cfg.info())?;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let (msg, _) = match rx.recv() {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        match msg {
            Msg::Ping => tx.send(&Msg::Pong { busy: busy.load(Ordering::Relaxed) }).map_err(|e| e.to_string())?,
            Msg::Bye => return Ok(()),
            Msg::Job { job } => {
                if let Err(e) = job.validate() {
                    tx.send(&Msg::Denied { reason: e.clone() }).map_err(|e| e.to_string())?;
                    return Err(e);
                }
                busy.fetch_add(1, Ordering::Relaxed);
                let r = run_job(&mut tx, rx, &job, cfg);
                busy.fetch_sub(1, Ordering::Relaxed);
                // One job per connection: the reader went to the job's cancel watcher.
                return r;
            }
            other => return Err(format!("unexpected {other:?}")),
        }
    }
}

fn blob_path(cfg: &ServerConfig, sha: &str) -> PathBuf {
    cfg.cache_dir.join("blobs").join(&sha[..2]).join(sha)
}

fn file_sha(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = auth::Hasher::default();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(auth::hex(&h.finish()))
}

fn run_job(tx: &mut Sender, mut rx: Receiver, job: &RemoteJob, cfg: &ServerConfig) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    // 1. Files: ask only for what the cache does not have.
    let mut need: Vec<String> = job.files.iter().filter(|f| !blob_path(cfg, &f.sha256).is_file()).map(|f| f.sha256.clone()).collect();
    need.sort();
    need.dedup();
    tx.send(&Msg::Need { sha256: need.clone() }).map_err(io)?;
    for _ in 0..need.len() {
        let (msg, payload) = rx.recv().map_err(io)?;
        let Msg::Blob { sha256, zlib } = msg else { return Err("expected a file".into()) };
        let size = job.files.iter().find(|f| f.sha256 == sha256).map_or(0, |f| f.size);
        let payload = proto::unpack(payload, zlib, size).map_err(io)?;
        if !need.contains(&sha256) || auth::hex(&auth::sha256(&payload)) != sha256 {
            tx.send(&Msg::Denied { reason: "a file does not match its hash".into() }).map_err(io)?;
            return Err("bad file".into());
        }
        let p = blob_path(cfg, &sha256);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(io)?;
        }
        let tmp = p.with_extension("part");
        std::fs::write(&tmp, &payload).map_err(io)?;
        std::fs::rename(&tmp, &p).map_err(io)?;
    }
    // 2. The job folder.
    let dir = cfg.cache_dir.join("jobs").join(&job.id);
    let _ = std::fs::remove_dir_all(&dir);
    for f in &job.files {
        let to = job::local_path(&dir, &f.path);
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d).map_err(io)?;
        }
        let from = blob_path(cfg, &f.sha256);
        if std::fs::hard_link(&from, &to).is_err() {
            std::fs::copy(&from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        }
    }
    let workdir = dir.join("work");
    std::fs::create_dir_all(&workdir).map_err(io)?;
    let mut plan = job.plan_for(&dir, &cfg.exe);
    let auto_line = job.auto_lighting.then(|| job::auto_lighting_for_worker(&mut plan, cfg.gpu.as_deref()));
    log::info!("worker: job {} ({}) starts, {} file(s)", job.id, job.name, job.files.len());
    tx.send(&Msg::Started).map_err(io)?;
    // 3. Cancel watcher: a Cancel frame or a closed connection stops the job.
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = Arc::clone(&cancel);
    let _ = rx.stream().set_read_timeout(None);
    let _ = std::thread::Builder::new().name("hp-worker-cancel".into()).spawn(move || {
        loop {
            match rx.recv() {
                Ok((Msg::Cancel | Msg::Bye, _)) | Err(_) => {
                    c2.store(true, Ordering::Relaxed);
                    return;
                }
                Ok(_) => {}
            }
        }
    });
    // 4. Run.
    let t0 = Instant::now();
    let handle = hp_compile::start(plan, &workdir);
    let mut last_beat = Instant::now();
    let mut log_lines = Vec::new();
    if let Some(line) = auto_line {
        log::info!("worker: {line}");
        log_lines.push(line.clone());
        tx.send(&Msg::Log { line }).map_err(io)?;
    }
    let (success, cancelled, leaked) = loop {
        if cancel.load(Ordering::Relaxed) {
            handle.cancel();
        }
        match handle.events.recv_timeout(Duration::from_millis(200)) {
            Ok(CompileEvent::StepStarted { index, kind, command_line }) => {
                log_lines.push(format!("== {} ==\n{command_line}", kind.english()));
                tx.send(&Msg::Step { index, name: kind.english().to_owned() }).map_err(io)?;
            }
            Ok(CompileEvent::Log { line, .. }) => {
                log_lines.push(line.clone());
                tx.send(&Msg::Log { line }).map_err(io)?;
            }
            Ok(CompileEvent::Progress { fraction, .. }) => {
                if last_beat.elapsed() > Duration::from_millis(500) {
                    tx.send(&Msg::Progress { fraction }).map_err(io)?;
                    last_beat = Instant::now();
                }
            }
            Ok(CompileEvent::Finished { success, cancelled, leaked, .. }) => {
                handle.wait();
                break (success, cancelled, leaked);
            }
            Ok(_) => {}
            Err(e) if e.is_timeout() => {
                if last_beat.elapsed() > Duration::from_secs(10) {
                    tx.send(&Msg::Pong { busy: 1 }).map_err(io)?;
                    last_beat = Instant::now();
                }
            }
            Err(_) => break (false, false, false),
        }
    };
    let total_ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
    let log_rel = "work/worker.log";
    let _ = std::fs::write(job::local_path(&dir, log_rel), log_lines.join("\n"));
    // 5. Results.
    let mut outputs = Vec::new();
    for rel in job.outputs.iter().map(String::as_str).chain([log_rel]) {
        let p = job::local_path(&dir, rel);
        if let (Ok(m), Some(sha)) = (std::fs::metadata(&p), file_sha(&p))
            && m.is_file()
        {
            outputs.push(JobFile { path: rel.to_owned(), size: m.len(), sha256: sha });
        }
    }
    tx.send(&Msg::Finished { success, cancelled, leaked, total_ms, error: None, outputs: outputs.clone() }).map_err(io)?;
    for o in &outputs {
        let bytes = std::fs::read(job::local_path(&dir, &o.path)).map_err(io)?;
        let (bytes, zlib) = proto::pack(&bytes);
        tx.send_with(&Msg::Output { path: o.path.clone(), zlib }, &bytes).map_err(io)?;
    }
    log::info!("worker: job {} done: success={success} cancelled={cancelled} leaked={leaked} {total_ms} ms", job.id);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
