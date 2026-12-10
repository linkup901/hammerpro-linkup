//! Vast.ai backend: find offers, estimate, rent a machine per map, set the worker up on it, destroy it.
//!
//! Money rules, enforced here and not only in the UI:
//! - at most `max_machines` machines per session, counted over the whole session (a re-rent counts);
//! - no machine is rented when the projected spend of the session would pass `cap_usd`;
//! - a watchdog destroys every machine of the session once the spend reaches the cap;
//! - every machine is destroyed when its map is done, on any error or timeout, when the session is dropped, and
//!   [`destroy_all_live`] destroys what is left when the app exits;
//! - every instance is labelled `<label_prefix><session>`, and [`cleanup_labelled`] destroys any instance with the
//!   prefix that a crashed session left behind.
//!
//! The API key is read from a file (Settings: Cloud API key file) into memory only. It goes to `curl` on stdin,
//! never on a command line, in a log or in an error message.
//!
//! How the compiler runs: Hammer Pro's compiler is a Windows program. The machines run a stock Ubuntu image with
//! SSH (the image Vast keeps ready for SSH), Wine is installed by the setup script, and `hammerpro.exe --worker`
//! runs under Wine bound to the machine's loopback; the main PC reaches it through an SSH tunnel.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use crate::guard::{self, Use};
use crate::ssh;

const API: &str = "https://console.vast.ai/api/v0";
pub const DEFAULT_IMAGE: &str = "vastai/base-image:stock-ubuntu24.04-2026-11-20";
pub const DEFAULT_LABEL_PREFIX: &str = "hammerpro-worker-";
/// Hard limits whatever the settings say.
pub const HARD_MAX_MACHINES: u32 = 16;
pub const HARD_MAX_CAP_USD: f64 = 100.0;
/// Minutes from rent to a ready worker, used by the estimate (image start, Wine, upload).
pub const SETUP_MINUTES: f64 = 9.0;

#[derive(Clone, Debug)]
pub struct CloudConfig {
    pub api_key_file: PathBuf,
    /// SSH private key; the public key is the same path with `.pub`.
    pub ssh_key_file: PathBuf,
    pub cap_usd: f64,
    pub max_machines: u32,
    /// Highest price per hour of one machine.
    pub max_dph: f64,
    pub min_reliability: f64,
    pub min_cores: u32,
    /// Two-letter country codes ranked first (empty: any country).
    pub prefer_countries: Vec<String>,
    pub image: String,
    pub disk_gb: u32,
    pub label_prefix: String,
    /// The worker program to upload (this executable).
    pub exe: PathBuf,
    /// Instances this PC created and has not seen destroyed (crash recovery).
    pub state_file: PathBuf,
    pub setup_timeout: Duration,
    pub job_timeout: Duration,
}

impl CloudConfig {
    pub fn checked(&self) -> Result<(), String> {
        if !(self.cap_usd > 0.0 && self.cap_usd <= HARD_MAX_CAP_USD) {
            return Err(format!("the spending cap must be above $0 and at most ${HARD_MAX_CAP_USD}"));
        }
        if self.max_machines == 0 || self.max_machines > HARD_MAX_MACHINES {
            return Err(format!("max machines must be 1 to {HARD_MAX_MACHINES}"));
        }
        if !(self.max_dph > 0.0) {
            return Err("the price limit per hour must be above $0".into());
        }
        Ok(())
    }
}

/// The API key, kept out of Debug and Display.
struct ApiKey(String);

impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApiKey(hidden)")
    }
}

fn read_key(path: &Path) -> Result<ApiKey, String> {
    let k = std::fs::read_to_string(path).map_err(|e| format!("cannot read the cloud API key file {}: {}", path.display(), e.kind()))?;
    let k = k.trim_start_matches('\u{feff}').trim().to_owned();
    if k.len() < 16 || k.chars().any(char::is_whitespace) {
        return Err(format!("{} does not look like a Vast API key (not shown)", path.display()));
    }
    Ok(ApiKey(k))
}

fn curl() -> &'static str {
    if cfg!(windows) { "curl.exe" } else { "curl" }
}

/// One API call. The key goes on curl's stdin as a header file (`-H @-`).
fn call(key: &ApiKey, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
    guard::check(Use::Cloud)?;
    // Paths are under /api/v0 unless they name their version (the instance list is /api/v1).
    let url = if path.starts_with("/api/") { format!("https://console.vast.ai{path}") } else { format!("{API}{path}") };
    let mut cmd = Command::new(curl());
    cmd.args(["-sS", "--max-time", "60", "-X", method, "-H", "@-", "-H", "Accept: application/json", "-w", "\n%{http_code}"]);
    if let Some(b) = body {
        cmd.args(["-H", "Content-Type: application/json", "--data-binary"]).arg(b.to_string());
    }
    cmd.arg(&url).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("curl: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = write!(stdin, "Authorization: Bearer {}\n", key.0);
    }
    let out = child.wait_with_output().map_err(|e| format!("curl: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).replace(&key.0, "<key>");
    let (body_text, code) = text.rsplit_once('\n').unwrap_or((&text, "0"));
    let code: u32 = code.trim().parse().unwrap_or(0);
    if !out.status.success() || !(200..300).contains(&code) {
        let snippet: String = body_text.chars().take(300).collect();
        let err = String::from_utf8_lossy(&out.stderr).replace(&key.0, "<key>");
        return Err(format!("Vast API {method} {path}: HTTP {code} {snippet} {}", err.trim()));
    }
    if body_text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(body_text).map_err(|e| format!("Vast API {path}: {e}"))
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Offer {
    pub id: u64,
    pub machine_id: u64,
    pub dph: f64,
    pub cores: f64,
    pub ram_mb: f64,
    pub gpu: String,
    pub reliability: f64,
    pub location: String,
    pub inet_down: f64,
}

fn offer_of(o: &Value) -> Option<Offer> {
    let f = |k: &str| o.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    Some(Offer {
        id: o.get("id")?.as_u64()?,
        machine_id: o.get("machine_id").and_then(Value::as_u64).unwrap_or(0),
        dph: f("dph_total"),
        cores: f("cpu_cores_effective").max(0.0),
        ram_mb: f("cpu_ram"),
        gpu: o.get("gpu_name").and_then(Value::as_str).unwrap_or_default().to_owned(),
        reliability: o.get("reliability2").or_else(|| o.get("reliability")).and_then(Value::as_f64).unwrap_or(0.0),
        location: o.get("geolocation").and_then(Value::as_str).unwrap_or_default().to_owned(),
        inet_down: f("inet_down"),
    })
}

/// Cheap, reliable machines with enough cores first: price per effective core, then price.
pub fn rank_offers(cfg: &CloudConfig, offers: Vec<Offer>) -> Vec<Offer> {
    let mut v: Vec<Offer> = offers
        .into_iter()
        .filter(|o| o.dph > 0.0 && o.dph <= cfg.max_dph && o.reliability >= cfg.min_reliability && o.cores >= f64::from(cfg.min_cores))
        .collect();
    let preferred = |o: &Offer| {
        let code = o.location.rsplit(',').next().unwrap_or("").trim();
        cfg.prefer_countries.is_empty() || cfg.prefer_countries.iter().any(|c| c.trim().eq_ignore_ascii_case(code))
    };
    v.sort_by(|a, b| {
        let pa = a.dph / a.cores.min(64.0);
        let pb = b.dph / b.cores.min(64.0);
        preferred(b).cmp(&preferred(a)).then(pa.total_cmp(&pb)).then(a.dph.total_cmp(&b.dph))
    });
    let mut seen = std::collections::HashSet::new();
    v.retain(|o| o.machine_id == 0 || seen.insert(o.machine_id));
    v
}

pub fn search_offers(cfg: &CloudConfig) -> Result<Vec<Offer>, String> {
    let key = read_key(&cfg.api_key_file)?;
    let q = json!({
        "verified": {"eq": true},
        "rentable": {"eq": true},
        "rented": {"eq": false},
        "num_gpus": {"eq": 1},
        "reliability2": {"gte": cfg.min_reliability},
        "cpu_cores_effective": {"gte": cfg.min_cores},
        "dph_total": {"lte": cfg.max_dph},
        "disk_space": {"gte": cfg.disk_gb},
        "inet_down": {"gte": 100},
        "inet_up": {"gte": 50},
        "order": [["dph_total", "asc"]],
        "type": "on-demand",
        "limit": 200,
    });
    let v = call(&key, "POST", "/bundles/", Some(&q))?;
    let offers = v.get("offers").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(rank_offers(cfg, offers.iter().filter_map(offer_of).collect()))
}

/// One map as the estimate sees it.
#[derive(Clone, Debug)]
pub struct MapCost {
    pub name: String,
    /// Expected compile time on this PC, ms.
    pub local_ms: u64,
}

#[derive(Serialize, Debug, Clone)]
pub struct EstimateRow {
    pub map: String,
    pub offer: u64,
    pub minutes: f64,
    pub usd: f64,
}

#[derive(Serialize, Debug, Clone)]
pub struct Estimate {
    pub machines: u32,
    pub rows: Vec<EstimateRow>,
    pub total_usd: f64,
    pub cap_usd: f64,
    /// Maps that would pass the cap: they stay on this PC.
    pub over_cap: Vec<String>,
}

/// The cost of sending `maps` to the cloud, one machine per map, the biggest maps first, within the cap.
pub fn estimate(cfg: &CloudConfig, offers: &[Offer], maps: &[MapCost], local_cores: u32) -> Estimate {
    let machines = (cfg.max_machines as usize).min(maps.len()).min(offers.len());
    let mut order: Vec<&MapCost> = maps.iter().collect();
    order.sort_by(|a, b| b.local_ms.cmp(&a.local_ms));
    let mut rows = Vec::new();
    let mut over = Vec::new();
    let mut total = 0.0;
    for (i, m) in order.iter().enumerate() {
        let Some(o) = offers.get(i).filter(|_| i < machines) else {
            over.push(m.name.clone());
            continue;
        };
        let speed = (o.cores / f64::from(local_cores.max(1))).clamp(0.25, 8.0);
        // Wine and older CPUs: count cloud cores at 70 %.
        let minutes = SETUP_MINUTES + m.local_ms as f64 / 60_000.0 / (speed * 0.7);
        let usd = o.dph * minutes / 60.0;
        if total + usd > cfg.cap_usd {
            over.push(m.name.clone());
            continue;
        }
        total += usd;
        rows.push(EstimateRow { map: m.name.clone(), offer: o.id, minutes, usd });
    }
    Estimate { machines: u32::try_from(rows.len()).unwrap_or(0), rows, total_usd: total, cap_usd: cfg.cap_usd, over_cap: over }
}

#[derive(Serialize, Debug, Clone)]
pub struct Rented {
    pub id: u64,
    pub label: String,
    pub dph: f64,
    #[serde(skip)]
    pub created: Instant,
    pub seconds: f64,
    pub destroyed: bool,
}

#[derive(Debug, Default)]
struct Ledger {
    rented: Vec<Rented>,
    destroyed_at: Vec<(u64, Instant)>,
}

/// Instances alive in this process, for the exit cleanup: (id, key file).
static LIVE: Mutex<Vec<(u64, PathBuf)>> = Mutex::new(Vec::new());

fn live() -> std::sync::MutexGuard<'static, Vec<(u64, PathBuf)>> {
    LIVE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A cloud session: everything rented for one batch.
pub struct Session {
    cfg: CloudConfig,
    key: ApiKey,
    pub id: String,
    ledger: Arc<Mutex<Ledger>>,
    /// Set by the watchdog when the cap is reached; the batch stops sending maps.
    pub capped: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    pub credit_before: Option<f64>,
}

#[derive(Serialize, Debug, Clone)]
pub struct SessionReport {
    pub session: String,
    pub instances: Vec<Rented>,
    /// Price per hour times the time each machine existed.
    pub estimated_spend_usd: f64,
    pub credit_before: Option<f64>,
    pub credit_after: Option<f64>,
    /// credit_before - credit_after (Vast bills by the second; the credit can lag a minute).
    pub billed_usd: Option<f64>,
    pub left_running: Vec<u64>,
}

fn spent(l: &Ledger) -> f64 {
    l.rented
        .iter()
        .map(|r| {
            let end = l.destroyed_at.iter().find(|(id, _)| *id == r.id).map_or_else(Instant::now, |(_, t)| *t);
            r.dph * end.duration_since(r.created).as_secs_f64() / 3600.0
        })
        .sum()
}

impl Session {
    /// Opens a session: reads the key, checks the SSH key, destroys what an earlier crashed session left.
    pub fn open(cfg: CloudConfig) -> Result<Session, String> {
        guard::check(Use::Cloud)?;
        cfg.checked()?;
        let key = read_key(&cfg.api_key_file)?;
        if !cfg.ssh_key_file.is_file() || !pub_key_path(&cfg.ssh_key_file).is_file() {
            return Err(format!("the SSH key {} (and its .pub) is missing", cfg.ssh_key_file.display()));
        }
        if !cfg.exe.is_file() {
            return Err(format!("{} is missing", cfg.exe.display()));
        }
        let left = cleanup_with(&key, &cfg)?;
        if !left.is_empty() {
            log::warn!("cloud: destroyed {} instance(s) left by an earlier session: {left:?}", left.len());
        }
        let credit_before = credit_of(&key);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let s = Session {
            id: format!("{stamp}"),
            key,
            ledger: Arc::new(Mutex::new(Ledger::default())),
            capped: Arc::new(AtomicBool::new(false)),
            stop: Arc::new(AtomicBool::new(false)),
            credit_before,
            cfg,
        };
        s.start_watchdog();
        Ok(s)
    }

    pub fn config(&self) -> &CloudConfig {
        &self.cfg
    }

    fn ledger(&self) -> std::sync::MutexGuard<'_, Ledger> {
        self.ledger.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn spent_usd(&self) -> f64 {
        spent(&self.ledger())
    }

    fn start_watchdog(&self) {
        let (ledger, capped, stop, cap) = (Arc::clone(&self.ledger), Arc::clone(&self.capped), Arc::clone(&self.stop), self.cfg.cap_usd);
        let key = ApiKey(self.key.0.clone());
        let file = self.cfg.state_file.clone();
        let _ = std::thread::Builder::new().name("hp-cloud-watchdog".into()).spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(5));
                let (over, alive): (bool, Vec<u64>) = {
                    let l = ledger.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    let alive = l.rented.iter().filter(|r| !l.destroyed_at.iter().any(|(id, _)| *id == r.id)).map(|r| r.id).collect();
                    // Destroy a little before the cap: destroying takes a few seconds.
                    (spent(&l) >= cap * 0.97, alive)
                };
                if over && !alive.is_empty() {
                    capped.store(true, Ordering::Relaxed);
                    log::warn!("cloud: the ${cap:.2} cap is reached; destroying {alive:?}");
                    for id in alive {
                        if destroy_with(&key, id).is_ok() {
                            ledger.lock().unwrap_or_else(std::sync::PoisonError::into_inner).destroyed_at.push((id, Instant::now()));
                            forget(&file, id);
                        }
                    }
                }
            }
        });
    }

    /// May one more machine at `dph` be rented for about `minutes`? Enforces max machines and the cap.
    pub fn may_rent(&self, dph: f64, minutes: f64) -> Result<(), String> {
        let l = self.ledger();
        if self.capped.load(Ordering::Relaxed) {
            return Err(format!("the ${:.2} spending cap is reached", self.cfg.cap_usd));
        }
        if l.rented.len() as u32 >= self.cfg.max_machines {
            return Err(format!("the limit of {} machine(s) per session is reached", self.cfg.max_machines));
        }
        // Every live machine runs on at least until its estimate; count it all.
        let projected = spent(&l) + dph * minutes / 60.0;
        if projected > self.cfg.cap_usd {
            return Err(format!("renting would pass the ${:.2} cap (projected ${projected:.2})", self.cfg.cap_usd));
        }
        Ok(())
    }

    /// Rents the offer. The instance is recorded before anything else so it is destroyed whatever happens next.
    pub fn rent(&self, offer: &Offer, minutes: f64) -> Result<u64, String> {
        self.may_rent(offer.dph, minutes)?;
        let label = format!("{}{}", self.cfg.label_prefix, self.id);
        let body = json!({
            "client_id": "me",
            "image": self.cfg.image,
            "disk": self.cfg.disk_gb,
            "label": label,
            "runtype": "ssh_direc ssh_proxy",
            "onstart": "touch /root/hp-onstart-ok",
            "cancel_unavail": true,
            "env": {},
        });
        let v = call(&self.key, "PUT", &format!("/asks/{}/", offer.id), Some(&body))?;
        let id = v.get("new_contract").and_then(Value::as_u64).ok_or_else(|| format!("rent refused: {}", v.to_string().chars().take(200).collect::<String>()))?;
        self.ledger().rented.push(Rented { id, label, dph: offer.dph, created: Instant::now(), seconds: 0.0, destroyed: false });
        live().push((id, self.cfg.api_key_file.clone()));
        remember(&self.cfg.state_file, id);
        log::info!("cloud: rented instance {id} (offer {}, ${:.3}/h, {} cores)", offer.id, offer.dph, offer.cores);
        Ok(id)
    }

    /// Destroys one instance (idempotent) and records when.
    pub fn destroy(&self, id: u64) -> Result<(), String> {
        if self.ledger().destroyed_at.iter().any(|(i, _)| *i == id) {
            return Ok(());
        }
        destroy_with(&self.key, id)?;
        self.ledger().destroyed_at.push((id, Instant::now()));
        live().retain(|(i, _)| *i != id);
        forget(&self.cfg.state_file, id);
        log::info!("cloud: destroyed instance {id}");
        Ok(())
    }

    /// Destroys everything of the session, then lists the account and destroys any instance of the session that
    /// is still there. Returns the ids still listed afterwards (should be empty).
    pub fn destroy_all(&self) -> Vec<u64> {
        let ids: Vec<u64> = self.ledger().rented.iter().map(|r| r.id).collect();
        for id in &ids {
            for _ in 0..3 {
                if self.destroy(*id).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        }
        let label = format!("{}{}", self.cfg.label_prefix, self.id);
        let list = match list_with(&self.key) {
            Ok(list) => list,
            Err(e) => {
                log::warn!("cloud: cannot list the instances to verify ({e})");
                return ids;
            }
        };
        let stragglers: Vec<u64> = list.iter().filter(|i| ids.contains(&i.0) || i.1 == label).map(|i| i.0).collect();
        if stragglers.is_empty() {
            return Vec::new();
        }
        for id in &stragglers {
            let _ = destroy_with(&self.key, *id);
        }
        std::thread::sleep(Duration::from_secs(3));
        list_with(&self.key)
            .map(|l| l.into_iter().filter(|i| stragglers.contains(&i.0)).map(|i| i.0).collect())
            .unwrap_or(stragglers)
    }

    pub fn report(&self) -> SessionReport {
        let credit_after = credit_of(&self.key);
        let left = list_with(&self.key)
            .map(|l| {
                let label = format!("{}{}", self.cfg.label_prefix, self.id);
                l.into_iter().filter(|i| i.1 == label).map(|i| i.0).collect()
            })
            .unwrap_or_default();
        let l = self.ledger();
        let instances = l
            .rented
            .iter()
            .map(|r| {
                let end = l.destroyed_at.iter().find(|(id, _)| *id == r.id).map(|(_, t)| *t);
                let mut r = r.clone();
                r.seconds = end.unwrap_or_else(Instant::now).duration_since(r.created).as_secs_f64();
                r.destroyed = end.is_some();
                r
            })
            .collect();
        SessionReport {
            session: self.id.clone(),
            instances,
            estimated_spend_usd: spent(&l),
            credit_before: self.credit_before,
            credit_after,
            billed_usd: self.credit_before.zip(credit_after).map(|(b, a)| b - a),
            left_running: left,
        }
    }

    /// Waits until the instance runs and has SSH, sets Wine and the worker up, opens the tunnel.
    /// Returns the machine; on error the caller destroys the instance.
    pub fn prepare(&self, id: u64, cancel: &AtomicBool, say: &mut dyn FnMut(&str)) -> Result<Machine, String> {
        let t0 = Instant::now();
        let deadline = |what: &str| -> Result<(), String> {
            if cancel.load(Ordering::Relaxed) || self.capped.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            if t0.elapsed() > self.cfg.setup_timeout {
                return Err(format!("{what}: no machine ready after {} min", self.cfg.setup_timeout.as_secs() / 60));
            }
            Ok(())
        };
        say("waiting for the machine to start");
        let (host, port) = loop {
            deadline("start")?;
            if let Ok(v) = call(&self.key, "GET", &format!("/instances/{id}/?owner=me"), None) {
                let i = v.get("instances").filter(|x| x.is_object()).unwrap_or(&v);
                let status = i.get("actual_status").and_then(Value::as_str).unwrap_or("");
                let host = i.get("ssh_host").and_then(Value::as_str).unwrap_or("");
                let port = i.get("ssh_port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()).unwrap_or(0);
                if status == "running" && !host.is_empty() && port > 0 {
                    break (host.to_owned(), port);
                }
                if matches!(status, "exited" | "offline") {
                    return Err(format!("the machine stopped ({status})"));
                }
            }
            std::thread::sleep(Duration::from_secs(8));
        };
        let public = std::fs::read_to_string(pub_key_path(&self.cfg.ssh_key_file)).map_err(|e| e.to_string())?;
        let _ = call(&self.key, "POST", &format!("/instances/{id}/ssh/"), Some(&json!({ "ssh_key": public.trim() })));
        let target = ssh::Target {
            host,
            port,
            user: "root".into(),
            key: self.cfg.ssh_key_file.clone(),
            known_hosts: self.cfg.state_file.with_file_name("known_hosts_workers"),
        };
        say("waiting for SSH");
        loop {
            deadline("ssh")?;
            if target.run("echo ok", Duration::from_secs(40)).is_ok_and(|o| o.contains("ok")) {
                break;
            }
            std::thread::sleep(Duration::from_secs(8));
        }
        say("installing Wine");
        target.run(SETUP_SCRIPT, self.cfg.setup_timeout.saturating_sub(t0.elapsed()).max(Duration::from_secs(60)))?;
        deadline("setup")?;
        say("uploading the worker");
        let packed = packed_exe(&self.cfg)?;
        let size = std::fs::metadata(&packed).map_or(0, |m| m.len());
        // Slow home uplinks: allow 32 KB/s, 15 minutes at least, 2 hours at most.
        let secs = (size / 32_000).clamp(900, 7200);
        target.upload(&packed, "/root/hpw/hammerpro.exe.gz", Duration::from_secs(secs))?;
        target.run("set -e\ncd /root/hpw\ngunzip -f hammerpro.exe.gz\n", Duration::from_secs(120))?;
        let password = crate::auth::generate_password();
        say("starting the worker");
        let start = format!(
            "set -e\ncd /root/hpw\numask 077\nprintf '%s\\n' '{password}' > pw.txt\n\
             W=$(command -v wine || command -v wine64 || echo /usr/lib/wine/wine64)\n\
             nohup env WINEDEBUG=-all WINEDLLOVERRIDES='mscoree,mshtml=' \"$W\" hammerpro.exe --worker --bind 127.0.0.1:{port} \
             --password-file pw.txt --cache cache --name vast-{id} > worker.log 2>&1 &\necho started\n",
            port = crate::DEFAULT_PORT
        );
        target.run(&start, Duration::from_secs(60))?;
        let local_port = ssh::free_port()?;
        let mut tunnel = target.tunnel(local_port, crate::DEFAULT_PORT)?;
        let address = format!("127.0.0.1:{local_port}");
        say("waiting for the worker");
        let started = Instant::now();
        let info = loop {
            deadline("worker")?;
            if started.elapsed() > Duration::from_secs(240) {
                let tail = target.run("tail -n 30 /root/hpw/worker.log 2>/dev/null; pgrep -fa hammerpro || true", Duration::from_secs(30)).unwrap_or_default();
                return Err(format!("the worker did not answer in 4 minutes; its log: {}", tail.trim()));
            }
            if !tunnel.alive() {
                tunnel = target.tunnel(local_port, crate::DEFAULT_PORT)?;
            }
            match crate::client::probe(&address, &password) {
                Ok((info, _)) => break info,
                Err(_) => std::thread::sleep(Duration::from_secs(5)),
            }
        };
        say(&format!("ready: {} cores ({} s)", info.cores, t0.elapsed().as_secs()));
        Ok(Machine { id, address, password, tunnel, target, info })
    }

    /// The worker log of a machine (for a failed job), last lines.
    pub fn machine_log(m: &Machine) -> String {
        m.target.run("tail -n 40 /root/hpw/worker.log 2>/dev/null", Duration::from_secs(30)).unwrap_or_default()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let left = self.destroy_all();
        if !left.is_empty() {
            log::error!("cloud: instances still listed after destroy: {left:?}; destroy them at https://cloud.vast.ai/instances/");
        }
    }
}

/// A ready machine: the worker answers at `address` (the local end of the tunnel).
pub struct Machine {
    pub id: u64,
    pub address: String,
    pub password: String,
    pub tunnel: ssh::Tunnel,
    pub target: ssh::Target,
    pub info: crate::WorkerInfo,
}

/// Installs Wine when missing (Ubuntu 24.04 and later: the distribution's Wine 9; older: WineHQ stable) and
/// makes the worker folder. Rust programs need Wine 9 or later (ProcessPrng).
pub const SETUP_SCRIPT: &str = r#"set -e
export DEBIAN_FRONTEND=noninteractive
mkdir -p /root/hpw/cache
if ! command -v wine >/dev/null 2>&1 && ! command -v wine64 >/dev/null 2>&1; then
  . /etc/os-release
  apt-get update -qq
  if [ "${VERSION_ID%%.*}" -ge 24 ]; then
    apt-get install -y -qq --no-install-recommends wine wine64 >/dev/null
  else
    dpkg --add-architecture i386
    apt-get install -y -qq --no-install-recommends wget gnupg ca-certificates >/dev/null
    mkdir -pm755 /etc/apt/keyrings
    wget -qO /etc/apt/keyrings/winehq-archive.key https://dl.winehq.org/wine-builds/winehq.key
    wget -qNP /etc/apt/sources.list.d/ "https://dl.winehq.org/wine-builds/ubuntu/dists/$VERSION_CODENAME/winehq-$VERSION_CODENAME.sources"
    apt-get update -qq
    apt-get install -y -qq --install-recommends winehq-stable >/dev/null
  fi
fi
W=$(command -v wine || command -v wine64 || echo /usr/lib/wine/wine64)
WINEDEBUG=-all WINEDLLOVERRIDES='mscoree,mshtml=' "$W" wineboot -i >/dev/null 2>&1 || true
"$W" --version
"#;

/// The worker program gzip-compressed for the upload (made once per build, kept beside the state file).
fn packed_exe(cfg: &CloudConfig) -> Result<PathBuf, String> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _g = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let out = cfg.state_file.with_file_name("hammerpro-worker.exe.gz");
    let newer = |a: &Path, b: &Path| {
        let m = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        matches!((m(a), m(b)), (Some(x), Some(y)) if x >= y)
    };
    if out.is_file() && newer(&out, &cfg.exe) {
        return Ok(out);
    }
    let data = std::fs::read(&cfg.exe).map_err(|e| format!("{}: {e}", cfg.exe.display()))?;
    let mut z = flate2::write::GzEncoder::new(Vec::with_capacity(data.len() / 3), flate2::Compression::best());
    z.write_all(&data).map_err(|e| e.to_string())?;
    let bytes = z.finish().map_err(|e| e.to_string())?;
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&out, bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(out)
}

fn pub_key_path(key: &Path) -> PathBuf {
    let mut s = key.as_os_str().to_owned();
    s.push(".pub");
    PathBuf::from(s)
}

fn destroy_with(key: &ApiKey, id: u64) -> Result<(), String> {
    match call(key, "DELETE", &format!("/instances/{id}/"), Some(&json!({}))) {
        Ok(_) => Ok(()),
        // Already gone.
        Err(e) if e.contains("HTTP 404") => Ok(()),
        Err(e) => Err(e),
    }
}

/// (id, label) of every instance of the account.
fn list_with(key: &ApiKey) -> Result<Vec<(u64, String)>, String> {
    // /api/v0/instances/ is deprecated: the v1 list, page by page.
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..40 {
        let path = match &token {
            Some(t) => format!("/api/v1/instances/?limit=100&next_token={t}"),
            None => "/api/v1/instances/?limit=100".to_owned(),
        };
        let v = call(key, "GET", &path, None)?;
        if v.get("success").and_then(Value::as_bool) == Some(false) {
            return Err(format!("Vast API instance list: {}", v.get("msg").and_then(Value::as_str).unwrap_or("refused")));
        }
        if let Some(a) = v.get("instances").and_then(Value::as_array) {
            out.extend(a.iter().filter_map(|i| {
                Some((i.get("id")?.as_u64()?, i.get("label").and_then(Value::as_str).unwrap_or_default().to_owned()))
            }));
        }
        token = v
            .get("next_token")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || "-_=.".contains(c)))
            .map(str::to_owned);
        if token.is_none() {
            break;
        }
    }
    Ok(out)
}

fn credit_of(key: &ApiKey) -> Option<f64> {
    call(key, "GET", "/users/current/", None).ok()?.get("credit").and_then(Value::as_f64)
}

fn remember(file: &Path, id: u64) {
    let mut ids = recorded(file);
    if !ids.contains(&id) {
        ids.push(id);
    }
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(file, serde_json::to_string(&ids).unwrap_or_default());
}

fn forget(file: &Path, id: u64) {
    let ids: Vec<u64> = recorded(file).into_iter().filter(|i| *i != id).collect();
    let _ = std::fs::write(file, serde_json::to_string(&ids).unwrap_or_default());
}

fn recorded(file: &Path) -> Vec<u64> {
    std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn cleanup_with(key: &ApiKey, cfg: &CloudConfig) -> Result<Vec<u64>, String> {
    let list = list_with(key)?;
    let mut ids = recorded(&cfg.state_file);
    ids.extend(list.iter().filter(|i| i.1.starts_with(&cfg.label_prefix)).map(|i| i.0));
    ids.sort_unstable();
    ids.dedup();
    let mut done = Vec::new();
    for id in ids {
        if destroy_with(key, id).is_ok() {
            forget(&cfg.state_file, id);
            if list.iter().any(|i| i.0 == id) {
                done.push(id);
            }
        }
    }
    Ok(done)
}

/// Destroys every instance whose label starts with the prefix, and those in the state file. Returns the ids
/// destroyed.
pub fn cleanup_labelled(cfg: &CloudConfig) -> Result<Vec<u64>, String> {
    cleanup_with(&read_key(&cfg.api_key_file)?, cfg)
}

/// (id, label, status, $/h) of every instance of the account, for the verification after a batch.
pub fn list_instances(cfg: &CloudConfig) -> Result<Vec<(u64, String)>, String> {
    list_with(&read_key(&cfg.api_key_file)?)
}

/// The account's credit, $.
pub fn credit(cfg: &CloudConfig) -> Result<Option<f64>, String> {
    Ok(credit_of(&read_key(&cfg.api_key_file)?))
}

/// Destroys every instance this process rented and has not destroyed yet (call on app exit).
pub fn destroy_all_live() {
    let all: Vec<(u64, PathBuf)> = live().drain(..).collect();
    for (id, file) in all {
        if let Ok(key) = read_key(&file) {
            let _ = destroy_with(&key, id);
            log::info!("cloud: destroyed instance {id} on exit");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> CloudConfig {
        CloudConfig {
            api_key_file: PathBuf::from("k"),
            ssh_key_file: PathBuf::from("id"),
            cap_usd: 3.0,
            max_machines: 4,
            max_dph: 0.6,
            min_reliability: 0.98,
            min_cores: 8,
            prefer_countries: Vec::new(),
            image: DEFAULT_IMAGE.into(),
            disk_gb: 16,
            label_prefix: DEFAULT_LABEL_PREFIX.into(),
            exe: PathBuf::from("hammerpro.exe"),
            state_file: PathBuf::from("state.json"),
            setup_timeout: Duration::from_secs(900),
            job_timeout: Duration::from_secs(3600),
        }
    }

    fn offer(id: u64, dph: f64, cores: f64, rel: f64) -> Offer {
        Offer { id, machine_id: id, dph, cores, ram_mb: 64_000.0, gpu: "x".into(), reliability: rel, location: String::new(), inet_down: 500.0 }
    }

    #[test]
    fn offers_are_filtered_and_ranked_by_price_per_core() {
        let v = rank_offers(&cfg(), vec![offer(1, 0.30, 16.0, 0.99), offer(2, 0.20, 32.0, 0.99), offer(3, 0.10, 32.0, 0.90), offer(4, 0.90, 64.0, 0.99), offer(5, 0.05, 4.0, 0.99)]);
        let ids: Vec<u64> = v.iter().map(|o| o.id).collect();
        assert_eq!(ids, vec![2, 1], "unreliable, too expensive and too small offers are dropped");
        let mut c = cfg();
        c.prefer_countries = vec!["DE".into()];
        let mut far = offer(6, 0.01, 32.0, 0.99);
        far.location = "Somewhere, KR".into();
        let mut near = offer(7, 0.30, 32.0, 0.99);
        near.location = "Germany, DE".into();
        let v = rank_offers(&c, vec![far, near]);
        assert_eq!(v[0].id, 7, "preferred countries first");
    }

    #[test]
    fn the_estimate_respects_cap_and_machines() {
        let offers = vec![offer(1, 0.40, 32.0, 0.99), offer(2, 0.40, 32.0, 0.99)];
        let maps: Vec<MapCost> = (0..3).map(|i| MapCost { name: format!("m{i}"), local_ms: 600_000 }).collect();
        let e = estimate(&cfg(), &offers, &maps, 16);
        assert_eq!(e.machines, 2, "one machine per map, no more than the offers");
        assert_eq!(e.over_cap.len(), 1);
        assert!(e.total_usd > 0.0 && e.total_usd <= 3.0);
        let mut small = cfg();
        small.cap_usd = 0.01;
        let e = estimate(&small, &offers, &maps, 16);
        assert_eq!(e.machines, 0);
        assert_eq!(e.over_cap.len(), 3);
    }

    #[test]
    fn bad_limits_are_refused() {
        let mut c = cfg();
        c.cap_usd = 0.0;
        assert!(c.checked().is_err());
        let mut c = cfg();
        c.max_machines = 0;
        assert!(c.checked().is_err());
        c.max_machines = 99;
        assert!(c.checked().is_err());
        assert!(cfg().checked().is_ok());
    }

    #[test]
    fn the_key_never_shows_in_debug() {
        assert_eq!(format!("{:?}", ApiKey("secret-secret-secret".into())), "ApiKey(hidden)");
    }

    #[test]
    fn the_spend_counts_destroyed_and_live_machines() {
        let t = Instant::now() - Duration::from_secs(3600);
        let mut l = Ledger::default();
        l.rented.push(Rented { id: 1, label: "a".into(), dph: 0.5, created: t, seconds: 0.0, destroyed: false });
        l.destroyed_at.push((1, t + Duration::from_secs(1800)));
        l.rented.push(Rented { id: 2, label: "a".into(), dph: 0.2, created: t, seconds: 0.0, destroyed: false });
        let s = spent(&l);
        assert!((s - (0.25 + 0.2)).abs() < 0.01, "{s}");
    }
}
