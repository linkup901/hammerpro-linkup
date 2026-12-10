//! The main PC's side: connect to a worker, prove the password, send a job, get the results.

use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::auth;
use crate::guard;
use crate::job::{self, RemoteJob};
use crate::proto::{self, Msg, PROTOCOL, Receiver, Sender, Side};
use crate::WorkerInfo;

/// Where the bytes of a job file come from.
pub enum Payload {
    File(PathBuf),
    Bytes(Vec<u8>),
}

impl Payload {
    fn read(&self) -> std::io::Result<Vec<u8>> {
        match self {
            Payload::File(p) => std::fs::read(p),
            Payload::Bytes(b) => Ok(b.clone()),
        }
    }
}

/// What happens on the worker while the job runs.
#[derive(Debug, Clone, PartialEq)]
pub enum RemoteEvent {
    Uploading { files: usize, bytes: u64 },
    Started,
    Step(String),
    Log(String),
    Progress(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteOutcome {
    pub success: bool,
    pub cancelled: bool,
    pub leaked: bool,
    pub total_ms: u64,
    /// The output files written into `out_dir` (relative path, local path).
    pub outputs: Vec<(String, PathBuf)>,
}

/// Why a job did not run to the end on the worker.
#[derive(Debug, Clone, PartialEq)]
pub enum RemoteError {
    /// The worker is gone (network, crash, timeout): the map should be compiled on this PC instead.
    Lost(String),
    /// The worker said no (password, protocol, refused job).
    Refused(String),
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RemoteError::Lost(e) => write!(f, "worker lost: {e}"),
            RemoteError::Refused(e) => write!(f, "worker refused: {e}"),
        }
    }
}

pub struct Client {
    tx: Sender,
    rx: Receiver,
    pub info: WorkerInfo,
    pub address: String,
}

/// Connects and authenticates. `address`: host:port (a bare host uses [`crate::DEFAULT_PORT`]).
pub fn connect(address: &str, password: &str, timeout: Duration) -> Result<Client, RemoteError> {
    guard::check(hp_net::guard(hp_net::Entry::WorkerClient)).map_err(RemoteError::Refused)?;
    let full = crate::with_default_port(address);
    let addr = full
        .to_socket_addrs()
        .map_err(|e| RemoteError::Lost(format!("{full}: {e}")))?
        .next()
        .ok_or_else(|| RemoteError::Lost(format!("{full}: no address")))?;
    let stream = TcpStream::connect_timeout(&addr, timeout).map_err(|e| RemoteError::Lost(format!("{full}: {e}")))?;
    let _ = stream.set_read_timeout(Some(timeout.max(Duration::from_secs(5))));
    let (mut tx, mut rx) = proto::split(stream, Side::Client).map_err(|e| RemoteError::Lost(e.to_string()))?;
    let lost = |e: std::io::Error| RemoteError::Lost(e.to_string());
    let cn = auth::random_bytes::<32>();
    tx.send(&Msg::Hello { protocol: PROTOCOL, nonce: auth::hex(&cn) }).map_err(lost)?;
    let sn = match rx.recv().map_err(lost)?.0 {
        Msg::Challenge { nonce, .. } => auth::unhex(&nonce).filter(|n| n.len() == 32).ok_or(RemoteError::Refused("bad nonce".into()))?,
        Msg::Denied { reason } => return Err(RemoteError::Refused(reason)),
        other => return Err(RemoteError::Refused(format!("unexpected {other:?}"))),
    };
    let key = auth::password_key(password);
    tx.send(&Msg::Auth { proof: auth::hex(&auth::client_proof(&key, &cn, &sn)) }).map_err(lost)?;
    let info = match rx.recv().map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof { RemoteError::Refused("wrong password".into()) } else { lost(e) }
    })?
    .0
    {
        Msg::Welcome { proof, info } => {
            let ok = auth::unhex(&proof).is_some_and(|p| auth::ct_eq(&p, &auth::server_proof(&key, &cn, &sn)));
            if !ok {
                return Err(RemoteError::Refused("the worker does not know the password".into()));
            }
            info
        }
        Msg::Denied { reason } => return Err(RemoteError::Refused(reason)),
        other => return Err(RemoteError::Refused(format!("unexpected {other:?}"))),
    };
    let session = auth::session_key(&key, &cn, &sn);
    tx.set_key(session);
    rx.set_key(session);
    Ok(Client { tx, rx, info, address: full })
}

/// Connects, asks how busy it is, says bye. Ok: what the worker is and its running jobs.
pub fn probe(address: &str, password: &str) -> Result<(WorkerInfo, u32), RemoteError> {
    let mut c = connect(address, password, Duration::from_secs(4))?;
    c.tx.send(&Msg::Ping).map_err(|e| RemoteError::Lost(e.to_string()))?;
    let busy = match c.rx.recv().map_err(|e| RemoteError::Lost(e.to_string()))?.0 {
        Msg::Pong { busy } => busy,
        other => return Err(RemoteError::Refused(format!("unexpected {other:?}"))),
    };
    let _ = c.tx.send(&Msg::Bye);
    Ok((c.info, busy))
}

/// No message for this long while a job runs: the worker is lost (it beats every 10 s).
const SILENCE: Duration = Duration::from_secs(90);

impl Client {
    /// Sends the job and its files, waits for the end, writes the outputs into `out_dir`.
    pub fn run_job(
        self,
        job: &RemoteJob,
        payloads: &[Payload],
        out_dir: &Path,
        cancel: &AtomicBool,
        on_event: &mut dyn FnMut(RemoteEvent),
    ) -> Result<RemoteOutcome, RemoteError> {
        let Client { mut tx, mut rx, .. } = self;
        let lost = |e: std::io::Error| RemoteError::Lost(e.to_string());
        tx.send(&Msg::Job { job: job.clone() }).map_err(lost)?;
        let _ = rx.stream().set_read_timeout(Some(Duration::from_secs(120)));
        let need = match rx.recv().map_err(lost)?.0 {
            Msg::Need { sha256 } => sha256,
            Msg::Denied { reason } => return Err(RemoteError::Refused(reason)),
            other => return Err(RemoteError::Refused(format!("unexpected {other:?}"))),
        };
        let bytes: u64 = job.files.iter().filter(|f| need.contains(&f.sha256)).map(|f| f.size).sum();
        on_event(RemoteEvent::Uploading { files: need.len(), bytes });
        for sha in &need {
            if cancel.load(Ordering::Relaxed) {
                tx.shutdown();
                return Ok(RemoteOutcome { success: false, cancelled: true, leaked: false, total_ms: 0, outputs: Vec::new() });
            }
            let i = job.files.iter().position(|f| &f.sha256 == sha).ok_or(RemoteError::Refused("asked for an unknown file".into()))?;
            let data = payloads.get(i).ok_or(RemoteError::Refused("missing payload".into()))?.read().map_err(|e| {
                RemoteError::Refused(format!("{}: {e}", job.files[i].path))
            })?;
            let (data, zlib) = crate::proto::pack(&data);
            tx.send_with(&Msg::Blob { sha256: sha.clone(), zlib }, &data).map_err(lost)?;
        }
        // The reader runs on its own thread so cancel and silence can be watched here.
        let _ = rx.stream().set_read_timeout(None);
        let (etx, erx) = mpsc::channel::<std::io::Result<(Msg, Vec<u8>)>>();
        let reader = std::thread::Builder::new().name("hp-worker-client".into()).spawn(move || {
            loop {
                let r = rx.recv();
                let end = r.is_err();
                if etx.send(r).is_err() || end {
                    return;
                }
            }
        });
        if reader.is_err() {
            return Err(RemoteError::Lost("cannot start a thread".into()));
        }
        let mut last = Instant::now();
        let mut cancel_sent = false;
        let mut finished: Option<(bool, bool, bool, u64, Vec<job::JobFile>)> = None;
        let mut outputs = Vec::new();
        loop {
            if cancel.load(Ordering::Relaxed) && !cancel_sent {
                let _ = tx.send(&Msg::Cancel);
                cancel_sent = true;
            }
            let (msg, payload) = match erx.recv_timeout(Duration::from_millis(200)) {
                Ok(Ok(m)) => m,
                Ok(Err(e)) => return Err(lost(e)),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if last.elapsed() > SILENCE {
                        tx.shutdown();
                        return Err(RemoteError::Lost(format!("no answer for {} s", SILENCE.as_secs())));
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(RemoteError::Lost("connection closed".into())),
            };
            last = Instant::now();
            match msg {
                Msg::Started => on_event(RemoteEvent::Started),
                Msg::Step { name, .. } => on_event(RemoteEvent::Step(name)),
                Msg::Log { line } => on_event(RemoteEvent::Log(line)),
                Msg::Progress { fraction } => on_event(RemoteEvent::Progress(fraction)),
                Msg::Pong { .. } => {}
                Msg::Denied { reason } => return Err(RemoteError::Refused(reason)),
                Msg::Finished { success, cancelled, leaked, total_ms, outputs: files, .. } => {
                    if files.is_empty() {
                        let _ = tx.send(&Msg::Bye);
                        return Ok(RemoteOutcome { success, cancelled, leaked, total_ms, outputs });
                    }
                    finished = Some((success, cancelled, leaked, total_ms, files));
                }
                Msg::Output { path, zlib } => {
                    let Some((success, cancelled, leaked, total_ms, files)) = &finished else {
                        return Err(RemoteError::Refused("output before the end".into()));
                    };
                    let Some(f) = files.iter().find(|f| f.path == path) else {
                        return Err(RemoteError::Refused(format!("unexpected output {path}")));
                    };
                    let payload = crate::proto::unpack(payload, zlib, f.size).map_err(lost)?;
                    if !job::safe_rel(&path) || auth::hex(&auth::sha256(&payload)) != f.sha256 {
                        return Err(RemoteError::Lost(format!("{path}: damaged in transfer")));
                    }
                    let name = path.rsplit('/').next().unwrap_or(&path);
                    let to = out_dir.join(name);
                    std::fs::create_dir_all(out_dir).map_err(lost)?;
                    let tmp = to.with_extension("part");
                    std::fs::write(&tmp, &payload).map_err(lost)?;
                    std::fs::rename(&tmp, &to).map_err(lost)?;
                    outputs.push((path, to));
                    if outputs.len() == files.len() {
                        let _ = tx.send(&Msg::Bye);
                        return Ok(RemoteOutcome { success: *success, cancelled: *cancelled, leaked: *leaked, total_ms: *total_ms, outputs });
                    }
                }
                other => return Err(RemoteError::Refused(format!("unexpected {other:?}"))),
            }
        }
    }
}
