use std::sync::OnceLock;
#[cfg(test)]
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// The normal priority of the process: for work the user is waiting on right now.
    Normal,
    BelowNormal,
    Idle,
}

pub fn cores() -> usize {
    std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get)
}

pub fn background_threads_for(cores: usize) -> usize {
    (cores / 2).min(cores.saturating_sub(2)).max(1)
}

pub fn background_threads() -> usize {
    background_threads_for(cores())
}

pub fn foreground_threads_for(cores: usize) -> usize {
    cores.saturating_sub(2).max(1)
}

pub fn foreground_threads() -> usize {
    foreground_threads_for(cores())
}

pub fn lower_current_thread(level: Level) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_IDLE,
        };
        let p = match level {
            Level::Normal => return,
            Level::BelowNormal => THREAD_PRIORITY_BELOW_NORMAL,
            Level::Idle => THREAD_PRIORITY_IDLE,
        };
        SetThreadPriority(GetCurrentThread(), p);
    }
    #[cfg(not(windows))]
    let _ = level;
}

pub fn builder(name: &'static str, threads: usize, level: Level) -> rayon::ThreadPoolBuilder {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .thread_name(move |i| format!("{name}-{i}"))
        .start_handler(move |_| lower_current_thread(level))
}

pub fn pool(name: &'static str, threads: usize, level: Level) -> Option<rayon::ThreadPool> {
    builder(name, threads, level).build().map_err(|e| log::warn!("cannot start the {name} threads: {e}")).ok()
}

pub fn configure_global() {
    static DONE: OnceLock<bool> = OnceLock::new();
    DONE.get_or_init(|| {
        builder("hp-shared", foreground_threads(), Level::BelowNormal)
            .stack_size(8 << 20)
            .build_global()
            .map_err(|e| log::warn!("the shared thread pool was already set up: {e}"))
            .is_ok()
    });
}

thread_local! {
    static UI_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Mark the calling thread as the UI thread: parallel work it starts through [`ui`] then runs on a pool of
/// its own at normal priority, so a frame never waits behind background loading or low priority threads
/// that a busy machine starves (a priority inversion that froze the editor for seconds).
pub fn mark_ui_thread() {
    UI_THREAD.with(|c| c.set(true));
}

pub fn on_ui_thread() -> bool {
    UI_THREAD.with(std::cell::Cell::get)
}

fn ui_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| pool("hp-ui", foreground_threads(), Level::Normal)).as_ref()
}

/// Run `f`, and the rayon work inside it, on the normal priority UI pool from any thread: for work the
/// user cannot start without (such as the render pipelines the views need), never for background loading.
pub fn urgent<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    match ui_pool() {
        Some(p) => p.install(f),
        None => f(),
    }
}

/// Run `f`, and the rayon work inside it, on the UI pool when called from the UI thread; anywhere else
/// `f` runs where it is, in the caller's pool. Only for short bursts the UI thread waits on.
pub fn ui<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    if !on_ui_thread() {
        return f();
    }
    match ui_pool() {
        Some(p) => p.install(f),
        None => f(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_work_does_not_wait_for_a_busy_shared_pool() {
        use rayon::prelude::*;
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let stop_rx = std::sync::Arc::new(std::sync::Mutex::new(stop_rx));
        for _ in 0..rayon::current_num_threads() * 2 {
            let rx = std::sync::Arc::clone(&stop_rx);
            rayon::spawn(move || {
                let _ =
                    rx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).recv_timeout(Duration::from_secs(20));
            });
        }
        let start = std::time::Instant::now();
        let sum = std::thread::spawn(|| {
            mark_ui_thread();
            assert!(on_ui_thread());
            ui(|| (0..100_000u64).into_par_iter().map(|v| v % 3).sum::<u64>())
        })
        .join()
        .unwrap();
        assert_eq!(sum, (0..100_000u64).map(|v| v % 3).sum::<u64>());
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        drop(stop_tx);
    }

    #[test]
    fn ui_runs_in_place_off_the_ui_thread() {
        assert!(!on_ui_thread());
        let name = ui(|| std::thread::current().name().map(str::to_owned));
        assert!(!name.is_some_and(|n| n.starts_with("hp-ui-")));
    }

    #[test]
    fn background_work_leaves_cores_free() {
        assert_eq!(background_threads_for(1), 1);
        assert_eq!(background_threads_for(2), 1);
        assert_eq!(background_threads_for(4), 2);
        assert_eq!(background_threads_for(6), 3);
        assert_eq!(background_threads_for(12), 6);
        assert_eq!(background_threads_for(32), 16);
        for c in 3..64 {
            assert!(background_threads_for(c) <= c / 2);
            assert!(background_threads_for(c) + 2 <= c);
        }
        assert_eq!(foreground_threads_for(12), 10);
        assert_eq!(foreground_threads_for(1), 1);
    }

    #[test]
    fn pools_run_work_on_their_own_capped_threads() {
        let p = pool("hp-sched-test", 2, Level::Idle).unwrap();
        assert_eq!(p.current_num_threads(), 2);
        let name = p.install(|| std::thread::current().name().map(str::to_owned));
        assert!(name.is_some_and(|n| n.starts_with("hp-sched-test-")));
    }
}
