//! CSEET compile workers over MCP: the workers list, discovery, status, batch dispatch and cancel.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
        disabled, unknown, with its name, cores, slots, the map it compiles and its last error) and the \
        shared password file (its path only; the password is never shown). offline_only tells whether workers are off by the network guard. get_worker_status checks the \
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
        "Changes the workers settings: use_this_pc, lan_enabled, password_file. Returns list_workers.",
        {
            "use_this_pc": boolean("Compile on this PC too."),
            "lan_enabled": boolean("Use the network workers."),
            "password_file": string("The shared password file (empty: the default in the settings folder).")
        }, [];
    discover_workers: Read, "Find compile workers",
        "Asks the network for workers (UDP broadcast; workers started with --lan answer) for `seconds` (default 2) \
        and lists them. With add true they are added to the list.",
        { "seconds": number("How long to listen.", 0.2, 10.0), "add": boolean("Add what answers to the list.") }, [];
    get_worker_status: Read, "Check the compile workers",
        "Checks every enabled network worker now (connects, proves the password both ways, asks how busy it is) and \
        returns each one's state, plus the running batch (see get_batch_status).",
        {}, [];
    dispatch_batch: Edit, "Batch compile on the workers",
        "Starts a batch compile of these maps on this PC and the workers (as File > Run > Batch compile), in the \
        background: biggest maps to the strongest machines, small ones fill the gaps; a worker that drops out has \
        its map compiled here; packing, copies into the game folder and cubemaps stay here. One batch at a time. \
        Poll get_batch_status; cancel_batch stops it.",
        {
            "maps": strings("The .vmf files (absolute paths).", 64),
            "preset": choice("Preset of every map (default: the compile window's).", &["draft", "normal", "final"]),
            "named_preset": string("A named compile preset for every map (list_compile_presets). Default: each map's assigned preset, if any."),
            "copy_to_maps": boolean("Copy each BSP into the game's maps folder (default: the setting)."),
            "bsp_beside_vmf": boolean("Save each BSP beside its VMF (default: the setting)."),
            "jobs": integer("Maps at once on this PC (0: auto; default: the setting).", 0, 8),
            "local_only": boolean("This PC only, whatever the workers settings.")
        }, ["maps"];
    get_batch_status: Read, "Batch status",
        "The batch of dispatch_batch: each map's state (waiting, the step and fraction, done with its time, failed \
        with the reason, cancelled), what the workers said, and once done the summary (where each map ran).",
        {}, [];
    cancel_batch: Edit, "Cancel the batch",
        "Stops the running batch: maps not started are dropped, running ones stop.",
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
    json!({
        "use_this_pc": w.use_this_pc,
        "lan_enabled": w.lan_enabled,
        "lan": lan,
        "password_file": w.password_path(),
        "password_file_exists": w.password_path().is_file(),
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
        ToolResult::json(json!({ "lan": lan, "batch": batch_json() }))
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

struct McpBatch {
    id: u64,
    names: Vec<String>,
    rows: Vec<BatchStatus>,
    messages: Vec<String>,
    running: bool,
    summary: Option<String>,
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
        s.workers.use_this_pc = true;
    }
    let named = a.opt_str("named_preset", super::tools::MAX_NAME)?.map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned);
    if let Some(n) = &named
        && hp_app::settings::compile_presets::find_preset(
            &hp_app::settings::compile_presets::all_presets(&s.named_presets),
            n,
        )
        .is_none()
    {
        return Err(format!("no compile preset called {n} (list_compile_presets)"));
    }
    let jobs: Vec<BatchJob> =
        maps.iter().map(|vmf| hp_ui_mapping::compile_presets::batch_job(vmf.clone(), preset, named.as_deref())).collect();
    let names: Vec<String> = maps.iter().map(|m| m.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())).collect();
    let (root, fs) = workers::batch_game(state);
    let cancel = Arc::new(AtomicBool::new(false));
    let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    *batch() = Some(McpBatch {
        id,
        names: names.clone(),
        rows: vec![BatchStatus::Waiting; jobs.len()],
        messages: Vec::new(),
        running: true,
        summary: None,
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
        let r = workers::run_batch_on_workers(&jobs, &s, root, fs, &cancel, &tx, None, &say);
        drop(tx);
        let _ = forward.join();
        if let Some(b) = batch().as_mut() {
            b.rows = r.statuses.clone();
            b.summary = Some(r.summary.clone());
            b.running = false;
        }
    });
    if let Err(e) = spawned {
        if let Some(b) = batch().as_mut() {
            b.running = false;
        }
        return Err(format!("cannot start the batch: {e}"));
    }
    Ok(ToolResult::json(json!({ "batch": id, "maps": names, "poll": "get_batch_status" })))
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
        assert!(v.get("cloud").is_none(), "no cloud in CSEET");
        let v = ok(&mut s, "set_workers", json!({ "lan_enabled": true }));
        assert_eq!(v["lan_enabled"], true);
        assert!(hp_ui_mapping::workers_ui::add_worker(&mut s.settings.compile.workers, "10.1.2.3", "box"));
        let v = ok(&mut s, "list_workers", json!({}));
        assert_eq!(v["lan"][0]["address"], "10.1.2.3");
        let v = ok(&mut s, "remove_worker", json!({ "address": "10.1.2.3:27960" }));
        assert_eq!(v["workers"]["lan"].as_array().map(Vec::len), Some(0));
        let v = ok(&mut s, "get_batch_status", json!({}));
        assert!(v["batch"].is_null() || v["id"].is_number());
    }
}
