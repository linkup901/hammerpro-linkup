use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use hp_app::settings::Settings;

const PENDING: &str = "pending.txt";
const RUNNING_PREFIX: &str = "running-";
const LOG_TAIL: usize = 200;
const KEEP_REPORTS: usize = 10;
const MAX_WORKER_REPORTS: usize = 3;

thread_local! {
    static IN_HOOK: Cell<bool> = const { Cell::new(false) };
}
static WORKER_REPORTS: AtomicUsize = AtomicUsize::new(0);
static LAST_REPORT: Mutex<Option<PathBuf>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingCrash {
    pub report: PathBuf,
    pub emergency_save: Option<PathBuf>,
    pub original: Option<PathBuf>,
    /// The run was not killed by a fault: the hang watchdog (or Windows) saw its window stop answering.
    pub hang: bool,
}

/// How the previous run of this app ended, as far as the files it left tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviousEnd {
    /// Closed normally (or by a Windows shutdown it answered): nothing to say.
    Clean,
    /// A panic, native exception, stack overflow, abort or lost graphics device.
    Crash,
    /// Ended while the hang watchdog had the window as not answering.
    Hang,
    /// Ended from outside without any crash record: Task Manager, taskkill /F, a power cut.
    Killed,
}

/// What a run that ended without its normal shutdown left behind.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeadRun {
    pub frozen: bool,
    pub windows_crash: bool,
    pub windows_hang: bool,
    pub shutdown: bool,
}

/// `crash_record`: a crash report was written before the process died (pending.txt).
pub fn classify(crash_record: bool, dead: &[DeadRun]) -> PreviousEnd {
    if crash_record {
        return PreviousEnd::Crash;
    }
    let unclean: Vec<&DeadRun> = dead.iter().filter(|d| !d.shutdown).collect();
    if unclean.iter().any(|d| d.windows_crash) {
        PreviousEnd::Crash
    } else if unclean.iter().any(|d| d.frozen || d.windows_hang) {
        PreviousEnd::Hang
    } else if unclean.is_empty() {
        PreviousEnd::Clean
    } else {
        PreviousEnd::Killed
    }
}

/// What start-up found about earlier runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Startup {
    /// Show the crash dialog for this.
    pub crash: Option<PendingCrash>,
    pub end: PreviousEnd,
    /// Maps the runs that ended uncleanly had open (for a quiet autosave offer).
    pub maps: Vec<PathBuf>,
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn now_millis() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

pub fn report_text(message: &str, location: &str, thread: &str, backtrace: &str, log: &[String]) -> String {
    let mut out = String::new();
    out.push_str(&format!("Hammer Pro {} crash report\n", env!("CARGO_PKG_VERSION")));
    out.push_str(&format!("time (unix): {}\n", now_secs()));
    out.push_str(&format!("os: {} {}\n", std::env::consts::OS, std::env::consts::ARCH));
    out.push_str(&format!("thread: {thread}\nlocation: {location}\nmessage: {message}\n\nbacktrace:\n{backtrace}\n"));
    out.push_str("\nlast log lines:\n");
    for line in log {
        out.push_str(line);
        out.push('\n');
    }
    out
}

pub fn write_report(dir: &Path, text: &str) -> std::io::Result<PathBuf> {
    let path = write_report_file(dir, text, "")?;
    std::fs::write(dir.join(PENDING), format!("{}\n", path.display()))?;
    Ok(path)
}

pub fn write_worker_report(dir: &Path, text: &str) -> std::io::Result<PathBuf> {
    write_report_file(dir, text, "-worker")
}

fn write_report_file(dir: &Path, text: &str, suffix: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let stamp = now_millis();
    let mut path = dir.join(format!("crash-{stamp}{suffix}.txt"));
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("crash-{stamp}{suffix}-{n}.txt"));
        n += 1;
    }
    std::fs::write(&path, text)?;
    prune_reports(dir);
    Ok(path)
}

pub fn read_report(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().filter(|t| !t.trim().is_empty())
}

pub fn add_emergency_save(dir: &Path, report: &Path, save: &Path, original: Option<&Path>) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(report) {
        let _ = writeln!(f, "\nemergency save: {}", save.display());
    }
    let original = original.map(|p| p.display().to_string()).unwrap_or_default();
    let _ = std::fs::write(dir.join(PENDING), format!("{}\n{}\n{original}\n", report.display(), save.display()));
}

fn prune_reports(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut reports: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("crash-")))
        .filter(|p| p.extension().is_some_and(|e| e == "txt"))
        .collect();
    reports.sort();
    let excess = reports.len().saturating_sub(KEEP_REPORTS);
    for old in reports.into_iter().take(excess) {
        let _ = std::fs::remove_file(old);
    }
}

pub fn take_pending(dir: &Path) -> Option<PendingCrash> {
    let marker = dir.join(PENDING);
    let text = std::fs::read_to_string(&marker).ok()?;
    let _ = std::fs::remove_file(&marker);
    let mut lines = text.lines().map(str::trim);
    let report = PathBuf::from(lines.next().filter(|l| !l.is_empty())?);
    let emergency_save = lines.next().filter(|l| !l.is_empty()).map(PathBuf::from).filter(|p| p.is_file());
    let original = lines.next().filter(|l| !l.is_empty() && emergency_save.is_some()).map(PathBuf::from);
    Some(PendingCrash { report, emergency_save, original, hang: false })
}

fn marker_name(pid: u32) -> String {
    format!("{RUNNING_PREFIX}{pid}.txt")
}

pub fn unexpected_end_text(previous_log: Option<&str>, previous_run: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!("Hammer Pro {} crash report\n", env!("CARGO_PKG_VERSION")));
    out.push_str(&format!("time (unix): {}\n", now_secs()));
    out.push_str(&format!("os: {} {}\n", std::env::consts::OS, std::env::consts::ARCH));
    out.push_str("message: the previous run ended without closing normally and without a panic ");
    out.push_str("(graphics driver crash, allocation failure, stack overflow, or the process was killed)\n");
    out.push_str(previous_run);
    out.push_str("\nlast log lines of that run:\n");
    match previous_log {
        Some(log) => {
            let lines: Vec<&str> = log.lines().collect();
            for line in &lines[lines.len().saturating_sub(LOG_TAIL)..] {
                out.push_str(line);
                out.push('\n');
            }
        }
        None => out.push_str("(no log file)\n"),
    }
    out
}

#[cfg(test)]
pub fn begin_session(
    dir: &Path,
    pid: u32,
    previous_log: Option<&Path>,
    alive: &dyn Fn(u32) -> bool,
) -> Option<PendingCrash> {
    begin_session_classified(dir, pid, previous_log, alive, false).crash
}

fn marker_maps(text: &str) -> impl Iterator<Item = PathBuf> + '_ {
    text.lines()
        .filter_map(|l| l.strip_prefix("map: "))
        .map(|p| PathBuf::from(p.trim()))
        .filter(|p| !p.as_os_str().is_empty())
}

/// Record which maps this run has open, so a kill can offer their autosaves quietly at the next start.
pub fn update_marker(dir: &Path, pid: u32, maps: &[PathBuf]) {
    let mut text = format!("{}\n", now_secs());
    for m in maps {
        text.push_str(&format!("map: {}\n", m.display()));
    }
    let path = dir.join(marker_name(pid));
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// Windows is ending the session: if the process is cut off before it clears its marker, it still counts as a
/// normal exit.
pub fn mark_shutdown(dir: &Path, pid: u32) {
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(dir.join(marker_name(pid))) {
        let _ = writeln!(f, "shutdown");
    }
}

/// `real_only`: show the crash dialog only for real crashes and recorded hangs, not for kills from outside.
pub fn begin_session_classified(
    dir: &Path,
    pid: u32,
    previous_log: Option<&Path>,
    alive: &dyn Fn(u32) -> bool,
    real_only: bool,
) -> Startup {
    let mut runs: Vec<DeadRun> = Vec::new();
    let mut maps: Vec<PathBuf> = Vec::new();
    let mut previous_run = String::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.filter_map(Result::ok) {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(other) = name
                .strip_prefix(RUNNING_PREFIX)
                .and_then(|n| n.strip_suffix(".txt"))
                .and_then(|n| n.parse::<u32>().ok())
            else {
                continue;
            };
            if other != pid && !alive(other) {
                let text = std::fs::read_to_string(e.path()).unwrap_or_default();
                let shutdown = text.lines().any(|l| l.trim() == "shutdown");
                if shutdown {
                    let _ = std::fs::remove_file(crate::native_crash::blackbox_path(dir, other));
                    runs.push(DeadRun { shutdown: true, ..DeadRun::default() });
                } else {
                    maps.extend(marker_maps(&text));
                    let run = crate::native_crash::previous_run(dir, other);
                    if previous_run.is_empty() {
                        previous_run = run.text.clone();
                    }
                    runs.push(DeadRun {
                        frozen: run.frozen,
                        windows_crash: run.windows_crash,
                        windows_hang: run.windows_hang,
                        shutdown: false,
                    });
                }
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    crate::native_crash::prune_blackboxes(dir, alive);
    let pending = take_pending(dir);
    let end = classify(pending.is_some(), &runs);
    let crash = match (pending, end) {
        (Some(p), _) => Some(p),
        (None, PreviousEnd::Clean) => None,
        (None, PreviousEnd::Killed) if real_only => None,
        (None, end) => {
            let log = previous_log.and_then(|p| std::fs::read_to_string(p).ok());
            let text = unexpected_end_text(log.as_deref(), &previous_run);
            write_report_file(dir, &text, "-unexpected").ok().map(|report| PendingCrash {
                report,
                emergency_save: None,
                original: None,
                hang: end == PreviousEnd::Hang,
            })
        }
    };
    if std::fs::create_dir_all(dir).is_ok() {
        let _ = std::fs::write(dir.join(marker_name(pid)), format!("{}\n", now_secs()));
    }
    maps.sort();
    maps.dedup();
    Startup { crash, end, maps }
}

/// True when `pid` is a running process of this same program (a reused pid of another program is not).
pub fn same_app_alive(pid: u32) -> bool {
    if !hp_mcp::registry::pid_alive(pid) {
        return false;
    }
    match (process_exe_name(pid), std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_owned()))) {
        (Some(theirs), Some(ours)) => theirs.eq_ignore_ascii_case(&ours),
        _ => true,
    }
}

#[cfg(windows)]
fn process_exe_name(pid: u32) -> Option<std::ffi::OsString> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(handle);
        if !ok {
            return None;
        }
        let full = PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize]));
        full.file_name().map(|n| n.to_owned())
    }
}

#[cfg(not(windows))]
fn process_exe_name(_pid: u32) -> Option<std::ffi::OsString> {
    None
}

pub fn end_session(dir: &Path, pid: u32) {
    let _ = std::fs::remove_file(dir.join(marker_name(pid)));
    let _ = std::fs::remove_file(crate::native_crash::blackbox_path(dir, pid));
}

pub fn write_device_lost_report(dir: &Path, reason: &str) -> std::io::Result<PathBuf> {
    let message = format!("the graphics device was lost: {reason}");
    let details = format!("(none: a driver reset, not a panic)\n\n{}", crate::native_crash::state_text());
    let text = report_text(&message, "", "main", &details, &crate::logger::recent_lines());
    let path = write_report(dir, &text)?;
    if let Ok(mut last) = LAST_REPORT.lock() {
        *last = Some(path.clone());
    }
    Ok(path)
}

pub fn remember_report(path: &Path) {
    if let Ok(mut last) = LAST_REPORT.lock() {
        *last = Some(path.to_path_buf());
    }
}

pub fn last_report() -> Option<PathBuf> {
    LAST_REPORT.lock().ok().and_then(|r| r.clone())
}

fn panic_message(info: &std::panic::PanicHookInfo<'_>) -> String {
    let payload = info.payload();
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "(no message)".to_owned()
    }
}

pub fn install_hook() {
    install_hook_at(Settings::crash_dir());
}

pub fn install_hook_at(dir: PathBuf) {
    crate::native_crash::install(dir.clone());
    crate::native_crash::start_watchdog();
    install_hook_in(dir);
}

pub fn install_hook_in(dir: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write as _;
        previous(info);
        if IN_HOOK.with(|h| h.replace(true)) {
            return;
        }
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed").to_owned();
        let message = panic_message(info);
        let location = info.location().map(|l| l.to_string()).unwrap_or_default();
        if name == "main" && !egui_wgpu::recovery::in_guarded_paint() {
            let backtrace =
                format!("{}\n{}", std::backtrace::Backtrace::force_capture(), crate::native_crash::state_text());
            let text = report_text(&message, &location, &name, &backtrace, &crate::logger::recent_lines_in_hook());
            match write_report(&dir, &text) {
                Ok(path) => {
                    let _ = writeln!(std::io::stderr(), "crash report written to {}", path.display());
                    if let Ok(mut last) = LAST_REPORT.lock() {
                        *last = Some(path);
                    }
                }
                Err(e) => {
                    let _ = writeln!(std::io::stderr(), "cannot write the crash report: {e}");
                }
            }
        } else if WORKER_REPORTS.fetch_add(1, Ordering::Relaxed) < MAX_WORKER_REPORTS {
            let backtrace = std::backtrace::Backtrace::force_capture().to_string();
            let text = report_text(&message, &location, &name, &backtrace, &crate::logger::recent_lines_in_hook());
            match write_worker_report(&dir, &text) {
                Ok(path) => {
                    log::error!("panic in thread {name} at {location}: {message} (report: {})", path.display())
                }
                Err(e) => log::error!("panic in thread {name} at {location}: {message} (no report: {e})"),
            }
        } else {
            log::error!("panic in thread {name} at {location}: {message}");
        }
        IN_HOOK.with(|h| h.set(false));
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_are_shown_once_with_their_emergency_save() {
        let dir = std::env::temp_dir().join(format!("hammerpro_crash_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let text = report_text("boom", "src/app.rs:1:1", "main", "frames", &["[INFO] hp: hello".to_owned()]);
        assert!(text.contains("boom") && text.contains("[INFO] hp: hello"));
        let report = write_report(&dir, &text).unwrap();
        let save = dir.join("map_emergency.vmf");
        std::fs::write(&save, "versioninfo {}").unwrap();
        let map = dir.join("room.vmf");
        add_emergency_save(&dir, &report, &save, Some(&map));
        let pending = take_pending(&dir).unwrap();
        assert_eq!(
            pending,
            PendingCrash { report: report.clone(), emergency_save: Some(save), original: Some(map), hang: false }
        );
        assert!(std::fs::read_to_string(&report).unwrap().contains("emergency save"));
        assert_eq!(take_pending(&dir), None, "shown once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_reports_are_not_pending_and_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("hammerpro_crash_worker_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = write_worker_report(&dir, "first").unwrap();
        let b = write_worker_report(&dir, "second").unwrap();
        assert_ne!(a, b, "two reports of one instant keep both");
        assert_eq!(read_report(&a).as_deref(), Some("first"));
        assert_eq!(read_report(&b).as_deref(), Some("second"));
        assert!(a.file_name().unwrap().to_string_lossy().starts_with("crash-"), "pruned with the others");
        assert_eq!(take_pending(&dir), None, "a worker panic is not offered at the next start");
        assert_eq!(read_report(&dir.join("gone.txt")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_run_that_did_not_close_is_reported_once() {
        let dir = std::env::temp_dir().join(format!("hammerpro_crash_session_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = dir.join("previous.log");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&log, "[INFO] hammerpro: hello\n[ERROR] hp_render: last words\n").unwrap();
        let dead = |_: u32| false;
        assert_eq!(begin_session(&dir, 10, Some(&log), &dead), None);
        end_session(&dir, 10);
        assert_eq!(begin_session(&dir, 11, Some(&log), &dead), None);
        let pending = begin_session(&dir, 12, Some(&log), &dead).expect("a report");
        let text = read_report(&pending.report).unwrap();
        assert!(text.contains("without closing normally") && text.contains("last words"), "{text}");
        assert!(text.contains("Windows error log:"), "{text}");
        assert_eq!(pending.emergency_save, None);
        let running = |pid: u32| pid == 12;
        assert_eq!(begin_session(&dir, 13, Some(&log), &running), None, "a live instance is not a crash");
        end_session(&dir, 13);
        end_session(&dir, 12);
        let _ = begin_session(&dir, 14, None, &dead);
        let report = write_report(&dir, "panic report").unwrap();
        let pending = begin_session(&dir, 15, None, &dead).expect("the panic report");
        assert_eq!(pending.report, report);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lost_device_leaves_a_pending_report() {
        let dir = std::env::temp_dir().join(format!("hammerpro_crash_lost_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let report = write_device_lost_report(&dir, "Unknown: driver reset").unwrap();
        assert_eq!(last_report().as_deref(), Some(report.as_path()));
        let text = read_report(&report).unwrap();
        assert!(text.contains("the graphics device was lost: Unknown: driver reset"), "{text}");
        assert_eq!(take_pending(&dir).map(|p| p.report), Some(report));
        let _ = std::fs::remove_dir_all(&dir);
    }

    const HOOK_CHILD_DIR: &str = "HP_CRASH_HOOK_CHILD_DIR";

    #[test]
    #[ignore = "run in a child process by panics_in_any_thread_leave_reports_even_with_stderr_closed"]
    fn panic_hook_child() {
        let Some(dir) = std::env::var_os(HOOK_CHILD_DIR) else { return };
        install_hook_in(PathBuf::from(dir));
        let spawn = |name: &str, message: &'static str| {
            std::thread::Builder::new().name(name.to_owned()).spawn(move || panic!("{message}")).unwrap()
        };
        assert!(spawn("hp-worker-test", "worker boom").join().is_err());
        assert!(spawn("main", "main boom").join().is_err());
        let _ = std::panic::take_hook();
    }

    #[test]
    fn panics_in_any_thread_leave_reports_even_with_stderr_closed() {
        let dir = std::env::temp_dir().join(format!("hammerpro_crash_hook_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash::tests::panic_hook_child", "--ignored", "--nocapture", "--test-threads", "1"])
            .env(HOOK_CHILD_DIR, &dir)
            .stdin(std::process::Stdio::null())
            .stderr(writer)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "the hook must not abort the process: {:?}
{stdout}",
            out.status
        );
        assert!(stdout.contains("1 passed"), "{stdout}");
        let reports: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("crash-")))
            .filter_map(|p| read_report(&p))
            .collect();
        assert!(
            reports.iter().any(|r| r.contains("thread: hp-worker-test") && r.contains("message: worker boom")),
            "{reports:?}"
        );
        assert!(reports.iter().any(|r| r.contains("thread: main") && r.contains("message: main boom")), "{reports:?}");
        let pending = take_pending(&dir).expect("a main thread panic is offered at the next start");
        assert!(read_report(&pending.report).is_some_and(|r| r.contains("main boom")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- CSEET: real crash vs killed vs shutdown ----

    /// Never a real Windows pid (they are multiples of 4), so no Windows error event can match it.
    const DEAD_PID: u32 = 3_999_999_999;
    const OTHER_PID: u32 = 3_999_999_997;

    fn fresh_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hammerpro_crashdlg_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn nobody_alive(_: u32) -> bool {
        false
    }

    #[test]
    fn classify_tells_the_cases_apart() {
        let killed = DeadRun::default();
        let frozen = DeadRun { frozen: true, ..DeadRun::default() };
        let wer_crash = DeadRun { windows_crash: true, ..DeadRun::default() };
        let wer_hang = DeadRun { windows_hang: true, ..DeadRun::default() };
        let shutdown = DeadRun { shutdown: true, frozen: true, ..DeadRun::default() };
        assert_eq!(classify(false, &[]), PreviousEnd::Clean);
        assert_eq!(classify(true, &[]), PreviousEnd::Crash, "a crash record alone is a crash");
        assert_eq!(classify(true, &[killed.clone()]), PreviousEnd::Crash);
        assert_eq!(classify(false, &[killed.clone()]), PreviousEnd::Killed, "a marker only is a kill");
        assert_eq!(classify(false, &[frozen.clone()]), PreviousEnd::Hang);
        assert_eq!(classify(false, &[wer_hang]), PreviousEnd::Hang);
        assert_eq!(classify(false, &[wer_crash, frozen]), PreviousEnd::Crash);
        assert_eq!(classify(false, &[shutdown.clone()]), PreviousEnd::Clean, "a Windows shutdown is a normal exit");
        assert_eq!(classify(false, &[shutdown, killed]), PreviousEnd::Killed);
    }

    #[test]
    fn a_marker_only_is_a_kill_and_shows_no_dialog() {
        let dir = fresh_dir("kill");
        let map = dir.join("my map.vmf");
        update_marker(&dir, DEAD_PID, std::slice::from_ref(&map));
        let s = begin_session_classified(&dir, 1, None, &nobody_alive, true);
        assert_eq!(s.end, PreviousEnd::Killed);
        assert_eq!(s.crash, None, "no crash dialog for a kill");
        assert_eq!(s.maps, vec![map]);
        assert!(!dir.join(marker_name(DEAD_PID)).exists(), "the stale marker is cleared");
        assert!(dir.join(marker_name(1)).exists(), "this run has its own marker");
        let reports = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with("crash-"));
        assert_eq!(reports.count(), 0, "no crash report is written for a kill");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_setting_off_keeps_the_old_dialog_for_kills() {
        let dir = fresh_dir("kill_old");
        update_marker(&dir, DEAD_PID, &[]);
        let s = begin_session_classified(&dir, 1, None, &nobody_alive, false);
        assert_eq!(s.end, PreviousEnd::Killed);
        let crash = s.crash.expect("with the setting off a kill still shows the dialog");
        assert!(!crash.hang);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crash_record_shows_the_dialog() {
        let dir = fresh_dir("record");
        update_marker(&dir, DEAD_PID, &[]);
        let report = write_report(&dir, "Hammer Pro crash report\nmessage: boom\n").unwrap();
        let s = begin_session_classified(&dir, 1, None, &nobody_alive, true);
        assert_eq!(s.end, PreviousEnd::Crash);
        assert_eq!(s.crash.map(|c| (c.report, c.hang)), Some((report, false)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_recorded_hang_shows_the_stopped_responding_dialog() {
        let dir = fresh_dir("hang");
        update_marker(&dir, DEAD_PID, &[]);
        std::fs::write(
            crate::native_crash::blackbox_path(&dir, DEAD_PID),
            "written at unix 1\nwindow not answering for: 12000 ms\n",
        )
        .unwrap();
        let s = begin_session_classified(&dir, 1, None, &nobody_alive, true);
        assert_eq!(s.end, PreviousEnd::Hang);
        let crash = s.crash.expect("a recorded hang shows the dialog");
        assert!(crash.hang, "with the stopped-responding wording");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_windows_shutdown_is_a_normal_exit() {
        let dir = fresh_dir("shutdown");
        update_marker(&dir, DEAD_PID, &[dir.join("a.vmf")]);
        mark_shutdown(&dir, DEAD_PID);
        let s = begin_session_classified(&dir, 1, None, &nobody_alive, true);
        assert_eq!(s.end, PreviousEnd::Clean);
        assert_eq!(s.crash, None);
        assert!(s.maps.is_empty(), "nothing is offered after a shutdown");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_running_instance_is_never_reported() {
        let dir = fresh_dir("alive");
        update_marker(&dir, OTHER_PID, &[]);
        let alive = |pid: u32| pid == OTHER_PID;
        let s = begin_session_classified(&dir, 1, None, &alive, true);
        assert_eq!(s.end, PreviousEnd::Clean);
        assert_eq!(s.crash, None);
        assert!(dir.join(marker_name(OTHER_PID)).exists(), "the live instance keeps its marker");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_app_alive_knows_itself_and_dead_pids() {
        assert!(same_app_alive(std::process::id()));
        assert!(!same_app_alive(DEAD_PID));
    }

    #[test]
    fn quiet_offers_only_autosaves_newer_than_the_map() {
        let dir = fresh_dir("quiet");
        let autosaves = dir.join("autosave");
        std::fs::create_dir_all(&autosaves).unwrap();
        let newer_map = dir.join("newer.vmf");
        let older_map = dir.join("older.vmf");
        std::fs::write(&newer_map, "versioninfo{}").unwrap();
        std::fs::write(&older_map, "versioninfo{}").unwrap();
        let saved = std::fs::metadata(&newer_map).unwrap().modified().unwrap();
        let secs = saved.duration_since(UNIX_EPOCH).unwrap().as_secs();
        let key_new = crate::autosave::map_key(Some(&newer_map));
        let key_old = crate::autosave::map_key(Some(&older_map));
        let fresh = autosaves.join(crate::autosave::file_name(&key_new, secs + 120));
        std::fs::write(&fresh, "x").unwrap();
        std::fs::write(autosaves.join(crate::autosave::file_name(&key_old, secs.saturating_sub(120))), "x").unwrap();
        let offers = crate::app::quiet_recovery_offers(&autosaves, &[newer_map.clone(), older_map]);
        assert_eq!(
            offers,
            vec![crate::app::RecoverPrompt { autosave: fresh, original: newer_map }],
            "only the newer autosave is offered"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Integration: a real child process, ended from outside or by a panic, then a fresh start.
    const LIFE_CHILD_DIR: &str = "HP_CRASH_LIFE_CHILD_DIR";
    const LIFE_CHILD_MODE: &str = "HP_CRASH_LIFE_CHILD_MODE";

    #[test]
    #[ignore = "run in a child process by kills_and_panics_of_a_real_process_are_told_apart"]
    fn life_child() {
        let Some(dir) = std::env::var_os(LIFE_CHILD_DIR).map(PathBuf::from) else { return };
        let mode = std::env::var(LIFE_CHILD_MODE).unwrap_or_default();
        let pid = std::process::id();
        let s = begin_session_classified(&dir, pid, None, &same_app_alive, true);
        assert_eq!(s.crash, None);
        update_marker(&dir, pid, &[dir.join("child.vmf")]);
        install_hook_in(dir.clone());
        std::fs::write(dir.join("ready.txt"), pid.to_string()).unwrap();
        if mode == "panic" {
            let _ =
                std::thread::Builder::new().name("main".into()).spawn(|| panic!("forced test panic")).unwrap().join();
            // The process dies without its normal shutdown, as a real crash does.
            std::process::exit(101);
        }
        std::thread::sleep(std::time::Duration::from_secs(120));
    }

    fn run_life_child(dir: &Path, mode: &str) -> std::process::Child {
        let _ = std::fs::remove_file(dir.join("ready.txt"));
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash::tests::life_child", "--ignored", "--nocapture", "--test-threads", "1"])
            .env(LIFE_CHILD_DIR, dir)
            .env(LIFE_CHILD_MODE, mode)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        while !dir.join("ready.txt").exists() {
            assert!(start.elapsed().as_secs() < 60, "the child never got ready");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        child
    }

    #[test]
    fn kills_and_panics_of_a_real_process_are_told_apart() {
        let dir = fresh_dir("life");
        // 1. Ended from outside (TerminateProcess, as Task Manager and taskkill /F do): no crash prompt.
        let mut child = run_life_child(&dir, "wait");
        let child_pid = child.id();
        assert!(dir.join(marker_name(child_pid)).exists());
        // A start while it still runs must not report it.
        let during = begin_session_classified(&dir, 1, None, &same_app_alive, true);
        assert_eq!(during.end, PreviousEnd::Clean, "a running instance is not reported");
        let _ = std::fs::remove_file(dir.join(marker_name(1)));
        child.kill().unwrap();
        let _ = child.wait();
        let after_kill = begin_session_classified(&dir, 1, None, &same_app_alive, true);
        assert_eq!(after_kill.end, PreviousEnd::Killed);
        assert_eq!(after_kill.crash, None, "no crash prompt after a kill");
        assert_eq!(after_kill.maps, vec![dir.join("child.vmf")]);
        let _ = std::fs::remove_file(dir.join(marker_name(1)));
        // 2. A panic: the crash prompt appears.
        let mut child = run_life_child(&dir, "panic");
        let status = child.wait().unwrap();
        assert!(!status.success());
        let after_panic = begin_session_classified(&dir, 1, None, &same_app_alive, true);
        assert_eq!(after_panic.end, PreviousEnd::Crash);
        let crash = after_panic.crash.expect("the crash prompt appears after a panic");
        assert!(read_report(&crash.report).is_some_and(|r| r.contains("forced test panic")));
        assert!(!crash.hang);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_reports_are_pruned() {
        let dir = std::env::temp_dir().join(format!("hammerpro_crash_prune_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..(KEEP_REPORTS + 5) {
            std::fs::write(dir.join(format!("crash-{:05}.txt", i)), "x").unwrap();
        }
        prune_reports(&dir);
        let count = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(count, KEEP_REPORTS);
        assert!(dir.join(format!("crash-{:05}.txt", KEEP_REPORTS + 4)).exists(), "the newest stay");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
