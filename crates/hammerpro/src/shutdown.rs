//! CSEET: a Windows shutdown, logoff or restart counts as a normal exit, not a crash.
//!
//! A hidden top-level window on its own thread answers WM_QUERYENDSESSION / WM_ENDSESSION. On the query it marks
//! the running marker "shutdown" (so even a hard cut-off afterwards is not reported) and asks the main thread for an
//! autosave of dirty maps; on the end it waits a few seconds for that save, then clears the marker.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const IDLE: u8 = 0;
const WANTED: u8 = 1;
const SAVING: u8 = 2;
const DONE: u8 = 3;
const SAVE_WAIT: Duration = Duration::from_secs(4);

static STATE: AtomicU8 = AtomicU8::new(IDLE);
static CTX: OnceLock<egui::Context> = OnceLock::new();
static DIR: OnceLock<PathBuf> = OnceLock::new();
static MAPS: Mutex<Option<Vec<PathBuf>>> = Mutex::new(None);

/// Start watching for the end of the Windows session (once per process).
pub fn ensure_started(ctx: &egui::Context, crash_dir: &Path) {
    if CTX.set(ctx.clone()).is_err() {
        return;
    }
    let _ = DIR.set(crash_dir.to_path_buf());
    #[cfg(windows)]
    {
        let _ = std::thread::Builder::new().name("hp-session-end".into()).stack_size(256 << 10).spawn(windows::run);
    }
}

/// Keep the running marker's list of open maps current (written only when it changes).
pub fn note_open_maps(maps: Vec<PathBuf>) {
    let Some(dir) = DIR.get() else { return };
    if STATE.load(Ordering::Acquire) != IDLE {
        return;
    }
    let mut last = MAPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if last.as_ref() == Some(&maps) {
        return;
    }
    crate::crash::update_marker(dir, std::process::id(), &maps);
    *last = Some(maps);
}

/// The main thread polls this each frame: true once when Windows asked to end the session.
pub fn take_wanted() -> bool {
    STATE.compare_exchange(WANTED, SAVING, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

/// The main thread finished its shutdown autosave.
pub fn save_done() {
    let _ = STATE.compare_exchange(SAVING, DONE, Ordering::AcqRel, Ordering::Acquire);
}

pub(crate) fn query_end_session() {
    if let Some(dir) = DIR.get() {
        crate::crash::mark_shutdown(dir, std::process::id());
    }
    let _ = STATE.compare_exchange(IDLE, WANTED, Ordering::AcqRel, Ordering::Acquire);
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

pub(crate) fn end_session(ending: bool) {
    if !ending {
        // The shutdown was cancelled: back to a normal run (the marker is rewritten with the next map change).
        STATE.store(IDLE, Ordering::Release);
        if let Ok(mut last) = MAPS.lock() {
            *last = None;
        }
        return;
    }
    let start = Instant::now();
    while matches!(STATE.load(Ordering::Acquire), WANTED | SAVING) && start.elapsed() < SAVE_WAIT {
        std::thread::sleep(Duration::from_millis(25));
    }
    if let Some(dir) = DIR.get() {
        crate::crash::end_session(dir, std::process::id());
    }
    log::info!("Windows is ending the session: closed as a normal exit");
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassW, TranslateMessage,
        WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW, WS_OVERLAPPED,
    };

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_QUERYENDSESSION => {
                super::query_end_session();
                1
            }
            WM_ENDSESSION => {
                super::end_session(wparam != 0);
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    pub(super) fn run() {
        let class: Vec<u16> = "HammerProSessionEnd\0".encode_utf16().collect();
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(proc);
            wc.hInstance = instance;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            // A top-level window that is never shown: message-only windows do not get the session broadcasts.
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                log::warn!("could not create the session-end window: a Windows shutdown may be reported as a kill");
                return;
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
