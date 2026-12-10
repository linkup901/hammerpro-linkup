//! CSEET compile workers over MCP: the workers list, discovery, status, the cloud estimate, batch dispatch and
//! cancel.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hp_app::AppState;
use hp_app::settings::CompilePresetSetting;
use hp_mcp::protocol::ToolResult;
use hp_ui_mapping::workers;
use hp_ui_mapping::{BatchEvent, BatchJob, BatchStatus};
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, Outcome, R, Worker};

domain! { "compile workers";
    list_workers: Read, "Compile workers",
        "The machines a batch compile uses (Settings > Compile > Workers): use_this_pc, the other PCs of the network \
        (lan_enabled, each worker's address, enabled flag and last known state: online, busy, offline, refused, \
        starting, disabled, unknown, with its name, cores, slots, the map it compiles and its last error), the \
        shared password file (its path only; the password is never shown), and the cloud settings (enabled, the API \
        key file and SSH key file paths and whether they exist, spending cap per batch, machines at most, price limit \
        per hour). offline_only tells whether workers are off by the network guard. get_worker_status checks the \
        workers now.",
        {}, [];
    add_worker: Edit, "Add a compile worker",
        "Adds another PC that runs hammerpro --worker (host or host:port, default port 27960), turns the network \
        workers on and checks it at once (state, name, cores, slots). It must use the same password file \
        (list_workers gives its path).",
        { "address": string("host or host:port of the worker."), "name": string("Optional shown name.") }, ["address"];
    remove_worker: Edit, "Remove a compile worker",
        "Removes a network worker from the list (by its address).",
        { "address": string("The worker's address as listed by list_workers.") }, ["address"];
    set_workers: Edit, "Set the compile workers",
        "Changes the workers settings: use_this_pc, lan_enabled, password_file, cloud_enabled, cloud_api_key_file \
        (a file holding the Vast API key; only its path is stored), cloud_ssh_key_file (SSH private key, .pub \
        beside it), cloud_cap_usd (spending cap per batch), cloud_max_machines, cloud_max_dph (price limit per hour), \
        cloud_min_cores, cloud_prefer_countries. Returns list_workers.",
        {
            "use_this_pc": boolean("Compile on this PC too."),
            "lan_enabled": boolean("Use the network workers."),
            "password_file": string("The shared password file (empty: the default in the settings folder)."),
            "cloud_enabled": boolean("Rent Vast.ai machines for batches (every batch still needs a confirmed estimate)."),
            "cloud_api_key_file": string("File holding the Vast API key (empty: none)."),
            "cloud_ssh_key_file": string("SSH private key file for the machines (empty: none)."),
            "cloud_cap_usd": number("Spending cap per batch, $.", 0.1, 100.0),
            "cloud_max_machines": integer("Machines per batch at most.", 1, 16),
            "cloud_max_dph": number("Price limit per hour of one machine, $.", 0.05, 5.0),
            "cloud_min_cores": integer("Fewest CPU cores of a rented machine.", 1, 256),
            "cloud_prefer_countries": strings("Two-letter country codes whose offers are ranked first (empty list: any).", 64)
        }, [];
    discover_workers: Read, "Find compile workers",
        "Asks the network for workers (UDP broadcast; workers started with --lan answer) for `seconds` (default 2) \
        and lists them. With add true they are added to the list.",
        { "seconds": number("How long to listen.", 0.2, 10.0), "add": boolean("Add what answers to the list.") }, [];
    get_worker_status: Read, "Check the compile workers",
        "Checks every enabled network worker now (connects, proves the password both ways, asks how busy it is) and \
        returns each one's state, plus the cloud machines of a running batch and the batch itself (see \
        get_batch_status).",
        {}, [];
    estimate_cloud_batch: Read, "Estimate a cloud batch",
        "Asks Vast.ai for offers and estimates what compiling these maps on rented machines would cost: one machine \
        per map, the biggest maps first, within the cap and the machine limit (maps over the cap stay on this PC). \
        Nothing is rented. Returns the rows (map, offer, minutes, $), the total and a confirm_token: pass it to \
        dispatch_batch within 15 minutes to rent.",
        { "maps": strings("The .vmf files (absolute paths).", 64) }, ["maps"];
    dispatch_batch: Edit, "Batch compile on the workers",
        "Starts a batch compile of these maps on this PC and the workers (as File > Run > Batch compile), in the \
        background: biggest maps to the strongest machines, small ones fill the gaps; a worker that drops out has \
        its map compiled here; packing, copies into the game folder and cubemaps stay here. The cloud is used only \
        with confirm_token from estimate_cloud_batch. One batch at a time. Poll get_batch_status; cancel_batch \
        stops it (cloud machines are destroyed).",
        {
            "maps": strings("The .vmf files (absolute paths).", 64),
            "preset": choice("Preset of every map (default: the compile window's).", &["draft", "normal", "final"]),
            "copy_to_maps": boolean("Copy each BSP into the game's maps folder (default: the setting)."),
            "bsp_beside_vmf": boolean("Save each BSP beside its VMF (default: the setting)."),
            "jobs": integer("Maps at once on this PC (0: auto; default: the setting).", 0, 8),
            "local_only": boolean("This PC only, whatever the workers settings."),
            "confirm_token": string("The token of estimate_cloud_batch: rent the machines it estimated.")
        }, ["maps"];
    get_batch_status: Read, "Batch status",
        "The batch of dispatch_batch: each map's state (waiting, the step and fraction, done with its time, failed \
        with the reason, cancelled), what the workers said (renting, setup), and once done the summary (where each \
        map ran) and the cloud report (instance ids, seconds, $/h, estimated and billed spend, instances still \
        listed).",
        {}, [];
    cancel_batch: Edit, "Cancel the batch",
        "Stops the running batch: maps not started are dropped, running ones stop, cloud machines are destroyed.",
        {}, [];
}

fn worker_json(state: &AppState) -> Value {
    let w = &state.settings.compile.workers;
    let table = hp_workers::status::snapshot();
    let lan: Vec<Value> = w
        .lan
        .iter()
        .map(|x| {
            let st = table.iter().find(|s| s.address == hp_workers::with_default_port(&x.address));
            json!({ "address": x.address, "name": x.name, "enabled": x.enabled, "status": st })
        })
        .collect();
    let exists = |p: &Option<PathBuf>| p.as_ref().is_some_and(|p| p.is_file());
    json!({
        "use_this_pc": w.use_this_pc,
        "lan_enabled": w.lan_enabled,
        "lan": lan,
        "password_file": w.password_path(),
        "password_file_exists": w.password_path().is_file(),
        "cloud": {
            "enabled": w.cloud.enabled,
            "api_key_file": w.cloud.api_key_file,
            "api_key_file_exists": exists(&w.cloud.api_key_file),
            "ssh_key_file": w.cloud.ssh_key_file,
            "ssh_key_file_exists": exists(&w.cloud.ssh_key_file),
            "cap_usd": w.cloud.cap_usd,
            "max_machines": w.cloud.max_machines,
            "max_dph": w.cloud.max_dph,
            "min_cores": w.cloud.min_cores,
            "prefer_countries": w.cloud.prefer_countries,
            "image": w.cloud.image,
        },
        "cloud_machines": table.iter().filter(|s| s.kind == "cloud").collect::<Vec<_>>(),
        "offline_only": hp_workers::guard::is_offline(),
    })
}

fn list_workers(state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    Ok(ToolResult::json(worker_json(state)))
}

fn add_worker(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let address = a.str("address", 256)?.trim().to_owned();
    if address.is_empty() || address.contains(char::is_whitespace) {
        return Err("address must be host or host:port".into());
    }
    let name = a.opt_str("name", 64)?.unwrap_or("").to_owned();
    let w = &mut state.settings.compile.workers;
    let added = hp_ui_mapping::workers_ui::add_worker(w, &address, &name);
    w.lan_enabled = true;
    state.settings_dirty = true;
    let pw = workers::password(w);
    Ok(Worker::spawn("add_worker", move || {
        let st = match pw {
            Ok(pw) => serde_json::to_value(hp_workers::status::probe(&address, &pw)).unwrap_or(Value::Null),
            Err(e) => json!({ "error": e }),
        };
        ToolResult::json(json!({ "added": added, "address": address, "status": st }))
    }))
}

fn remove_worker(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let address = a.str("address", 256)?;
    let removed = hp_ui_mapping::workers_ui::remove_worker(&mut state.settings.compile.workers, address);
    if !removed {
        return Err(format!("no worker {address}"));
    }
    state.settings_dirty = true;
    Ok(ToolResult::json(json!({ "removed": address, "workers": worker_json(state) })))
}

fn opt_path(a: &Args<'_>, key: &str) -> R<Option<Option<PathBuf>>> {
    Ok(a.opt_str(key, 1024)?.map(|s| (!s.trim().is_empty()).then(|| PathBuf::from(s.trim()))))
}

fn set_workers(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let mut w = state.settings.compile.workers.clone();
    if let Some(v) = a.opt_bool("use_this_pc")? {
        w.use_this_pc = v;
    }
    if let Some(v) = a.opt_bool("lan_enabled")? {
        w.lan_enabled = v;
    }
    if let Some(p) = opt_path(a, "password_file")? {
        w.password_file = p;
    }
    if let Some(v) = a.opt_bool("cloud_enabled")? {
        w.cloud.enabled = v;
    }
    if let Some(p) = opt_path(a, "cloud_api_key_file")? {
        w.cloud.api_key_file = p;
    }
    if let Some(p) = opt_path(a, "cloud_ssh_key_file")? {
        w.cloud.ssh_key_file = p;
    }
    if let Some(v) = a.opt_f64("cloud_cap_usd", 0.1, hp_workers::vast::HARD_MAX_CAP_USD)? {
        w.cloud.cap_usd = v;
    }
    if let Some(v) = a.opt_u64("cloud_max_machines", 1, u64::from(hp_workers::vast::HARD_MAX_MACHINES))? {
        w.cloud.max_machines = v as u32;
    }
    if let Some(v) = a.opt_f64("cloud_max_dph", 0.05, 5.0)? {
        w.cloud.max_dph = v;
    }
    if let Some(v) = a.opt_u64("cloud_min_cores", 1, 256)? {
        w.cloud.min_cores = v as u32;
    }
    if let Some(list) = a.get("cloud_prefer_countries") {
        let list = list.as_array().ok_or("cloud_prefer_countries must be a list")?;
        w.cloud.prefer_countries = list
            .iter()
            .map(|c| c.as_str().map(|s| s.trim().to_ascii_uppercase()).filter(|s| s.len() == 2).ok_or("country codes have two letters"))
            .collect::<Result<_, _>>()?;
    }
    state.settings.compile.workers = w;
    state.settings_dirty = true;
    Ok(ToolResult::json(worker_json(state)))
}

fn discover_workers(_state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let secs = a.opt_f64("seconds", 0.2, 10.0)?.unwrap_or(2.0);
    let add = a.opt_bool("add")?.unwrap_or(false);
    Ok(Worker::spawn_then("discover_workers", move || match hp_workers::discovery::discover(Duration::from_secs_f64(secs)) {
        Ok(found) => {
            let result = ToolResult::json(json!({ "found": found, "added": add }));
            let apply: Option<super::tools::ApplyFn> = add.then(|| {
                let found = found.clone();
                Box::new(move |state: &mut AppState| {
                    for f in &found {
                        hp_ui_mapping::workers_ui::add_worker(&mut state.settings.compile.workers, &f.address, &f.name);
                    }
                    state.settings_dirty = true;
                    None
                }) as super::tools::ApplyFn
            });
            (result, apply)
        }
        Err(e) => (ToolResult::error(format!("discover_workers: {e}")), None),
    }))
}

fn get_worker_status(state: &mut AppState, _a: &Args<'_>) -> R<Outcome> {
    let w = state.settings.compile.workers.clone();
    Ok(Worker::spawn("get_worker_status", move || {
        let addrs: Vec<String> = w.lan.iter().filter(|x| x.enabled).map(|x| x.address.clone()).collect();
        let lan = match workers::password(&w) {
            Ok(pw) => serde_json::to_value(hp_workers::status::probe_all(&addrs, &pw)).unwrap_or(Value::Null),
            Err(e) => json!({ "error": e }),
        };
        let cloud: Vec<_> = hp_workers::status::snapshot().into_iter().filter(|s| s.kind == "cloud").collect();
        ToolResult::json(json!({ "lan": lan, "cloud": cloud, "batch": batch_json() }))
    }))
}

fn map_list(a: &Args<'_>) -> R<Vec<PathBuf>> {
    let v = a.get("maps").and_then(Value::as_array).ok_or("maps must be a list of .vmf files")?;
    if v.is_empty() || v.len() > 64 {
        return Err("maps: 1 to 64 files".into());
    }
    v.iter()
        .map(|m| {
            let p = PathBuf::from(m.as_str().ok_or("maps must be strings")?);
            let ok = p.is_absolute() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("vmf")) && p.is_file();
            if ok { Ok(p) } else { Err(format!("{} is not an existing absolute .vmf", p.display())) }
        })
        .collect()
}

/// Cloud estimates waiting for dispatch_batch: token, when, the estimate.
static PENDING: Mutex<Vec<(String, Instant, workers::Confirmed)>> = Mutex::new(Vec::new());

fn estimate_cloud_batch(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let maps = map_list(a)?;
    let cloud = state.settings.compile.workers.cloud.clone();
    if !cloud.enabled {
        return Err("the cloud is off (set_workers cloud_enabled true)".into());
    }
    let preset = state.settings.compile.preset;
    Ok(Worker::spawn("estimate_cloud_batch", move || {
        let jobs: Vec<BatchJob> = maps.into_iter().map(|vmf| BatchJob { vmf, preset }).collect();
        match workers::cloud_estimate(&cloud, &workers::map_costs(&jobs)) {
            Ok((estimate, offers)) => {
                let token = hp_workers::auth::hex(&hp_workers::auth::random_bytes::<12>());
                let shown: Vec<Value> = estimate
                    .rows
                    .iter()
                    .map(|r| {
                        let o = offers.iter().find(|o| o.id == r.offer);
                        json!({ "map": r.map, "offer": r.offer, "minutes": r.minutes, "usd": r.usd, "cores": o.map(|o| o.cores), "dph": o.map(|o| o.dph), "location": o.map(|o| o.location.clone()) })
                    })
                    .collect();
                let out = json!({
                    "rows": shown, "machines": estimate.machines, "total_usd": estimate.total_usd,
                    "cap_usd": estimate.cap_usd, "stay_on_this_pc": estimate.over_cap, "confirm_token": token,
                    "note": "nothing is rented until dispatch_batch gets this token (valid 15 minutes)",
                });
                let mut p = PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                p.retain(|(_, t, _)| t.elapsed() < Duration::from_secs(900));
                p.push((token, Instant::now(), workers::Confirmed { estimate, offers }));
                ToolResult::json(out)
            }
            Err(e) => ToolResult::error(format!("estimate_cloud_batch: {e}")),
        }
    }))
}

struct McpBatch {
    id: u64,
    names: Vec<String>,
    rows: Vec<BatchStatus>,
    messages: Vec<String>,
    running: bool,
    summary: Option<String>,
    cloud: Option<hp_workers::vast::SessionReport>,
    cancel: Arc<AtomicBool>,
}

static BATCH: Mutex<Option<McpBatch>> = Mutex::new(None);

fn batch() -> std::sync::MutexGuard<'static, Option<McpBatch>> {
    BATCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn status_json(s: &BatchStatus) -> Value {
    match s {
        BatchStatus::Waiting => json!({ "state": "waiting" }),
        BatchStatus::Running { step, fraction } => json!({ "state": "running", "step": step, "fraction": fraction }),
        BatchStatus::Done { ms } => json!({ "state": "done", "ms": ms }),
        BatchStatus::Failed(e) => json!({ "state": "failed", "error": e }),
        BatchStatus::Cancelled => json!({ "state": "cancelled" }),
    }
}

fn batch_json() -> Value {
    let b = batch();
    let Some(b) = b.as_ref() else { return Value::Null };
    json!({
        "id": b.id,
        "running": b.running,
        "maps": b.names.iter().zip(&b.rows).map(|(n, s)| json!({ "map": n, "status": status_json(s) })).collect::<Vec<_>>(),
        "messages": b.messages.iter().rev().take(30).rev().collect::<Vec<_>>(),
        "summary": b.summary,
        "cloud": b.cloud,
    })
}

fn dispatch_batch(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let maps = map_list(a)?;
    if batch().as_ref().is_some_and(|b| b.running) {
        return Err("a batch is running (get_batch_status, cancel_batch)".into());
    }
    let mut s = state.settings.compile.clone();
    s.launch_game = false;
    let preset = match a.opt_enum("preset", &["draft", "normal", "final"])?.as_deref() {
        Some("draft") => CompilePresetSetting::Draft,
        Some("normal") => CompilePresetSetting::Normal,
        Some("final") => CompilePresetSetting::Final,
        _ => s.preset,
    };
    if let Some(v) = a.opt_bool("copy_to_maps")? {
        s.copy_to_maps = v;
    }
    if let Some(v) = a.opt_bool("bsp_beside_vmf")? {
        s.bsp_beside_vmf = v;
    }
    if let Some(v) = a.opt_u64("jobs", 0, 8)? {
        s.parallel_jobs = v as u32;
    }
    if a.opt_bool("local_only")? == Some(true) {
        s.workers.lan_enabled = false;
        s.workers.cloud.enabled = false;
        s.workers.use_this_pc = true;
    }
    let confirmed = match a.opt_str("confirm_token", 64)? {
        Some(tok) => {
            if !s.workers.cloud.enabled {
                return Err("confirm_token given but the cloud is off".into());
            }
            let mut p = PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let i = p
                .iter()
                .position(|(t, at, _)| t == tok && at.elapsed() < Duration::from_secs(900))
                .ok_or("unknown or expired confirm_token (estimate_cloud_batch again)")?;
            Some(p.remove(i).2)
        }
        None => None,
    };
    let cloud_note = (s.workers.cloud.enabled && confirmed.is_none()).then_some("the cloud is not used: no confirm_token");
    let jobs: Vec<BatchJob> = maps.iter().map(|vmf| BatchJob { vmf: vmf.clone(), preset }).collect();
    let names: Vec<String> = maps.iter().map(|m| m.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())).collect();
    let (root, fs) = workers::batch_game(state);
    let cancel = Arc::new(AtomicBool::new(false));
    let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    *batch() = Some(McpBatch {
        id,
        names: names.clone(),
        rows: vec![BatchStatus::Waiting; jobs.len()],
        messages: cloud_note.map(str::to_owned).into_iter().collect(),
        running: true,
        summary: None,
        cloud: None,
        cancel: Arc::clone(&cancel),
    });
    let spawned = std::thread::Builder::new().name("hp-mcp-batch".into()).spawn(move || {
        let (tx, rx) = std::sync::mpsc::channel::<BatchEvent>();
        let forward = std::thread::spawn(move || {
            for ev in rx {
                if let BatchEvent::Row(i, st) = ev
                    && let Some(b) = batch().as_mut()
                    && let Some(r) = b.rows.get_mut(i)
                {
                    *r = st;
                }
            }
        });
        let say = |m: String| {
            if let Some(b) = batch().as_mut() {
                b.messages.push(m);
            }
        };
        let r = workers::run_batch_on_workers(&jobs, &s, root, fs, &cancel, &tx, None, confirmed, &say);
        drop(tx);
        let _ = forward.join();
        if let Some(b) = batch().as_mut() {
            b.rows = r.batch.statuses.clone();
            b.summary = Some(r.batch.summary.clone());
            b.cloud = r.cloud;
            b.running = false;
        }
    });
    if let Err(e) = spawned {
        if let Some(b) = batch().as_mut() {
            b.running = false;
        }
        return Err(format!("cannot start the batch: {e}"));
    }
    let cloud = cloud_note.map_or_else(|| json!("as set (network workers when on; the cloud with the confirmed estimate)"), |n| json!(n));
    Ok(ToolResult::json(json!({ "batch": id, "maps": names, "cloud": cloud, "poll": "get_batch_status" })))
}

fn get_batch_status(_state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let v = batch_json();
    if v.is_null() {
        return Ok(ToolResult::json(json!({ "batch": null, "note": "no batch yet (dispatch_batch)" })));
    }
    Ok(ToolResult::json(v))
}

fn cancel_batch(_state: &mut AppState, _a: &Args<'_>) -> R<ToolResult> {
    let b = batch();
    match b.as_ref() {
        Some(b) if b.running => {
            b.cancel.store(true, Ordering::Relaxed);
            Ok(ToolResult::json(json!({ "cancelled": b.id })))
        }
        _ => Err("no batch is running".into()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::ok;

    #[test]
    fn workers_are_listed_set_and_removed() {
        let _lang = hp_app::testing::lang_lock();
        let mut s = hp_app::testing::test_state();
        let v = ok(&mut s, "list_workers", json!({}));
        assert_eq!(v["use_this_pc"], true);
        assert_eq!(v["lan_enabled"], false);
        assert_eq!(v["cloud"]["cap_usd"], 3.0);
        assert_eq!(v["cloud"]["max_machines"], 4);
        let v = ok(&mut s, "set_workers", json!({ "cloud_enabled": true, "cloud_cap_usd": 2.5, "cloud_max_machines": 2, "lan_enabled": true }));
        assert_eq!(v["cloud"]["enabled"], true);
        assert_eq!(v["cloud"]["cap_usd"], 2.5);
        assert_eq!(v["cloud"]["max_machines"], 2);
        assert!(hp_ui_mapping::workers_ui::add_worker(&mut s.settings.compile.workers, "10.1.2.3", "box"));
        let v = ok(&mut s, "list_workers", json!({}));
        assert_eq!(v["lan"][0]["address"], "10.1.2.3");
        let v = ok(&mut s, "remove_worker", json!({ "address": "10.1.2.3:27960" }));
        assert_eq!(v["workers"]["lan"].as_array().map(Vec::len), Some(0));
        let v = ok(&mut s, "get_batch_status", json!({}));
        assert!(v["batch"].is_null() || v["id"].is_number());
    }
}
