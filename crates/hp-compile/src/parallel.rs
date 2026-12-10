//! CSEET: parallel batch compiles.
//!
//! Runs several map compiles at once ("jobs"), longest first, and keeps them from stepping on each other:
//! - a GPU token: steps marked [`StepResource::Gpu`] run one at a time across all jobs;
//! - a serial lock: steps that touch shared places (the game's maps folder, the game itself) run one at a time;
//! - an optional RAM cap: a job only starts while the sum of the running jobs' estimates stays under it;
//! - jobs whose work folder or output file is the same never run together.
//!
//! Nothing here knows about a particular game, mod or compiler.

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::plan::{Step, StepAction, StepKind};

/// What a compile step needs from the machine while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum StepResource {
    /// Processor work: overlaps freely with other jobs.
    #[default]
    Cpu,
    /// Heavy graphics-card work (a GPU lighting compiler): one at a time across the batch.
    Gpu,
    /// Writes into a shared place (the game's maps folder) or starts the game: one at a time.
    Serial,
}

/// The resource a step takes: its own marking, else Serial for copies into the maps folder and game launches.
pub fn resource_of(step: &Step) -> StepResource {
    if step.resource != StepResource::Cpu {
        return step.resource;
    }
    match (step.kind, &step.action) {
        (StepKind::CopyToMaps | StepKind::LaunchGame, _) | (_, StepAction::Spawn) => StepResource::Serial,
        _ => StepResource::Cpu,
    }
}

#[derive(Debug, Default)]
struct Gate {
    busy: Mutex<bool>,
    freed: Condvar,
}

impl Gate {
    fn acquire(&self, cancel: &AtomicBool) -> bool {
        let mut busy = self.busy.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while *busy {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            busy = self
                .freed
                .wait_timeout(busy, Duration::from_millis(100))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        *busy = true;
        true
    }

    fn release(&self) {
        *self.busy.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = false;
        self.freed.notify_all();
    }
}

/// Tokens shared by every job of one batch.
#[derive(Debug, Default)]
pub struct Gates {
    gpu: Gate,
    serial: Gate,
}

/// Held while a gated step runs; releases the token when dropped.
pub struct GateGuard<'a>(Option<&'a Gate>);

impl Drop for GateGuard<'_> {
    fn drop(&mut self) {
        if let Some(g) = self.0 {
            g.release();
        }
    }
}

impl Gates {
    pub fn new() -> Arc<Gates> {
        Arc::new(Gates::default())
    }

    /// Waits for the token of `resource` (Cpu needs none). None when cancelled while waiting.
    pub fn acquire(&self, resource: StepResource, cancel: &AtomicBool) -> Option<GateGuard<'_>> {
        let gate = match resource {
            StepResource::Cpu => return Some(GateGuard(None)),
            StepResource::Gpu => &self.gpu,
            StepResource::Serial => &self.serial,
        };
        gate.acquire(cancel).then_some(GateGuard(Some(gate)))
    }
}

/// The batch's gates, carried by a plan. Plans compare equal whatever their gates.
#[derive(Clone, Default)]
pub struct SharedGates(pub Option<Arc<Gates>>);

impl std::fmt::Debug for SharedGates {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "SharedGates(on)" } else { "SharedGates(off)" })
    }
}

impl PartialEq for SharedGates {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// One map of a batch, as the scheduler sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct JobSpec {
    /// Index of the job in the caller's list.
    pub id: usize,
    /// Expected cost: the last compile time in ms, else the map file size. Bigger runs first.
    pub weight: u64,
    /// The folder the compilers work in (intermediate files).
    pub work_dir: PathBuf,
    /// The compiled file the job writes.
    pub output: PathBuf,
    /// Estimated peak memory, MB (0: unknown).
    pub ram_mb: u64,
}

fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let p = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
        let s = p.to_string_lossy().replace('\\', "/");
        let s = s.trim_end_matches('/');
        if cfg!(windows) { s.to_lowercase() } else { s.to_owned() }
    };
    norm(a) == norm(b)
}

/// Why two jobs cannot run together, if they cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    SameWorkDir,
    SameOutput,
}

pub fn conflict(a: &JobSpec, b: &JobSpec) -> Option<Conflict> {
    if same_path(&a.output, &b.output) {
        Some(Conflict::SameOutput)
    } else if same_path(&a.work_dir, &b.work_dir) {
        Some(Conflict::SameWorkDir)
    } else {
        None
    }
}

/// Every conflicting pair (ids), for the log.
pub fn conflicts(jobs: &[JobSpec]) -> Vec<(usize, usize, Conflict)> {
    let mut out = Vec::new();
    for (i, a) in jobs.iter().enumerate() {
        for b in &jobs[i + 1..] {
            if let Some(c) = conflict(a, b) {
                out.push((a.id, b.id, c));
            }
        }
    }
    out
}

/// Number of jobs "Auto" picks: one per 4 logical cores and per 4 GB of memory, 1 to 4.
pub fn auto_jobs(cores: usize, ram_mb: u64) -> usize {
    let by_cores = cores / 4;
    let by_ram = usize::try_from(ram_mb / 4096).unwrap_or(usize::MAX);
    by_cores.min(by_ram).clamp(1, 4)
}

/// Physical memory of this machine in MB (0 when unknown).
pub fn total_ram_mb() -> u64 {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = u32::try_from(std::mem::size_of::<MEMORYSTATUSEX>()).unwrap_or(0);
        if GlobalMemoryStatusEx(&raw mut m) != 0 {
            return m.ullTotalPhys / (1024 * 1024);
        }
    }
    0
}

/// Resolves the jobs setting: 0 is Auto, anything else is clamped to 1..=8.
pub fn resolve_jobs(setting: u32) -> usize {
    if setting == 0 {
        auto_jobs(std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get), total_ram_mb())
    } else {
        (setting as usize).clamp(1, 8)
    }
}

/// A rough peak-memory guess for compiling a map file of `vmf_bytes` bytes, MB.
pub fn estimate_ram_mb(vmf_bytes: u64) -> u64 {
    512 + vmf_bytes / (1024 * 1024) * 40
}

/// Longest-first order of the jobs (ties: caller order).
pub fn order(jobs: &[JobSpec]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..jobs.len()).collect();
    idx.sort_by(|&a, &b| jobs[b].weight.cmp(&jobs[a].weight).then(a.cmp(&b)));
    idx.into_iter().map(|i| jobs[i].id).collect()
}

/// Decides which job runs next. Pure: the threads around it live in [`run_jobs`].
#[derive(Debug)]
pub struct Scheduler {
    pending: Vec<JobSpec>,
    running: Vec<JobSpec>,
    slots: usize,
    ram_cap_mb: u64,
}

impl Scheduler {
    pub fn new(jobs: Vec<JobSpec>, slots: usize, ram_cap_mb: u64) -> Scheduler {
        let ids = order(&jobs);
        let mut pending: Vec<JobSpec> = Vec::with_capacity(jobs.len());
        for id in ids {
            if let Some(j) = jobs.iter().find(|j| j.id == id) {
                pending.push(j.clone());
            }
        }
        Scheduler { pending, running: Vec::new(), slots: slots.max(1), ram_cap_mb }
    }

    pub fn is_done(&self) -> bool {
        self.pending.is_empty() && self.running.is_empty()
    }

    pub fn running(&self) -> usize {
        self.running.len()
    }

    /// The next job that may start now: a free slot, no conflict with a running job, and room under the RAM cap
    /// (a job always may start when nothing runs, so a too-big job still runs, alone).
    pub fn next(&mut self) -> Option<JobSpec> {
        if self.running.len() >= self.slots {
            return None;
        }
        let used: u64 = self.running.iter().map(|j| j.ram_mb).sum();
        let pos = self.pending.iter().position(|j| {
            self.running.iter().all(|r| conflict(r, j).is_none())
                && (self.running.is_empty() || self.ram_cap_mb == 0 || used + j.ram_mb <= self.ram_cap_mb)
        })?;
        let job = self.pending.remove(pos);
        self.running.push(job.clone());
        Some(job)
    }

    pub fn finish(&mut self, id: usize) {
        self.running.retain(|j| j.id != id);
    }

    /// Drops the jobs that have not started (cancel); returns their ids.
    pub fn drain_pending(&mut self) -> Vec<usize> {
        self.pending.drain(..).map(|j| j.id).collect()
    }
}

type RunState<T> = (Scheduler, Vec<bool>, Vec<(usize, Option<T>)>);

/// Runs `work(job, slot)` for every job on up to `slots` threads, by the [`Scheduler`]'s rules.
/// `slot` (0..slots) is free while the job runs: use it to give jobs their own scratch folders.
/// A panicking job counts as failed (`None`) and the others go on. Returns (id, result) in finishing order.
/// When `cancel` is set, the jobs that did not start are returned with `None` and no work.
pub fn run_jobs<T: Send>(
    jobs: Vec<JobSpec>,
    slots: usize,
    ram_cap_mb: u64,
    cancel: &AtomicBool,
    work: impl Fn(&JobSpec, usize) -> T + Sync,
) -> Vec<(usize, Option<T>)> {
    run_jobs_on(jobs, &vec![1; slots.max(1)], &|_| true, ram_cap_mb, cancel, work)
}

/// The free slot a job goes to: the strongest one still usable (ties: the lowest index).
pub fn pick_slot(busy: &[bool], strengths: &[u64], usable: &dyn Fn(usize) -> bool) -> Option<usize> {
    (0..busy.len())
        .filter(|&i| !busy[i] && usable(i))
        .max_by(|&a, &b| strengths.get(a).cmp(&strengths.get(b)).then(b.cmp(&a)))
}

/// CSEET compile workers: [`run_jobs`] over slots of different strengths (this PC's slots, then other machines).
/// Jobs go longest-first and each takes the strongest free slot, so big maps land on the strongest machines and
/// small maps fill the gaps. A slot for which `usable` turns false (a worker that dropped out, a cloud machine that
/// is done) takes no more jobs.
pub fn run_jobs_on<T: Send>(
    jobs: Vec<JobSpec>,
    strengths: &[u64],
    usable: &(dyn Fn(usize) -> bool + Sync),
    ram_cap_mb: u64,
    cancel: &AtomicBool,
    work: impl Fn(&JobSpec, usize) -> T + Sync,
) -> Vec<(usize, Option<T>)> {
    let slots = strengths.len().max(1);
    let state: Mutex<RunState<T>> =
        Mutex::new((Scheduler::new(jobs, slots, ram_cap_mb), vec![false; slots], Vec::new()));
    let changed = Condvar::new();
    let lock = || state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    std::thread::scope(|scope| {
        for _ in 0..slots {
            scope.spawn(|| {
                loop {
                    let (job, slot) = {
                        let mut g = lock();
                        loop {
                            if cancel.load(Ordering::Relaxed) {
                                let dropped = g.0.drain_pending();
                                g.2.extend(dropped.into_iter().map(|id| (id, None)));
                            }
                            if g.0.is_done() {
                                changed.notify_all();
                                return;
                            }
                            if let Some(slot) = pick_slot(&g.1, strengths, usable)
                                && let Some(job) = g.0.next()
                            {
                                g.1[slot] = true;
                                break (job, slot);
                            }
                            if !g.0.is_done() && g.0.running() == 0 && (0..g.1.len()).all(|i| !usable(i)) {
                                // No slot left at all: the jobs that did not start are not run.
                                let dropped = g.0.drain_pending();
                                g.2.extend(dropped.into_iter().map(|id| (id, None)));
                                continue;
                            }
                            g = changed
                                .wait_timeout(g, Duration::from_millis(200))
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .0;
                        }
                    };
                    let result = std::panic::catch_unwind(AssertUnwindSafe(|| work(&job, slot))).ok();
                    let mut g = lock();
                    g.0.finish(job.id);
                    g.1[slot] = false;
                    g.2.push((job.id, result));
                    changed.notify_all();
                }
            });
        }
    });
    state.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner).2
}

/// One line of the end-of-batch table.
#[derive(Debug, Clone, PartialEq)]
pub struct SummaryRow {
    pub map: String,
    pub result: String,
    pub ms: Option<u64>,
}

/// A plain-text table: map, result, time; then the batch's wall-clock time.
pub fn summary_table(rows: &[SummaryRow], wall_ms: u64) -> String {
    let fmt = |ms: u64| {
        let s = ms / 1000;
        if s >= 60 { format!("{}m{:02}s", s / 60, s % 60) } else { format!("{}.{}s", s, (ms % 1000) / 100) }
    };
    let w = rows.iter().map(|r| r.map.chars().count()).max().unwrap_or(3).max(3);
    let rw = rows.iter().map(|r| r.result.chars().count()).max().unwrap_or(6).max(6);
    let mut out = format!("{:<w$}  {:<rw$}  time\n", "map", "result");
    for r in rows {
        let time = r.ms.map_or_else(|| "-".to_owned(), fmt);
        out.push_str(&format!("{:<w$}  {:<rw$}  {}\n", r.map, r.result, time));
    }
    out.push_str(&format!("wall clock: {}\n", fmt(wall_ms)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;

    fn job(id: usize, weight: u64, dir: &str, out: &str) -> JobSpec {
        JobSpec { id, weight, work_dir: PathBuf::from(dir), output: PathBuf::from(out), ram_mb: 0 }
    }

    #[test]
    fn longest_first_then_small_ones_fill_free_slots() {
        let jobs = vec![job(0, 10, "/a", "/a/x.bsp"), job(1, 500, "/b", "/b/y.bsp"), job(2, 50, "/c", "/c/z.bsp")];
        assert_eq!(order(&jobs), vec![1, 2, 0]);
        let mut s = Scheduler::new(jobs, 2, 0);
        assert_eq!(s.next().map(|j| j.id), Some(1));
        assert_eq!(s.next().map(|j| j.id), Some(2));
        assert_eq!(s.next(), None, "two slots");
        s.finish(2);
        assert_eq!(s.next().map(|j| j.id), Some(0), "the small map fills the freed slot while the big one runs");
        s.finish(0);
        s.finish(1);
        assert!(s.is_done());
    }

    #[test]
    fn same_folder_or_output_never_run_together() {
        let jobs =
            vec![job(0, 9, "/maps/w", "/maps/a.bsp"), job(1, 8, "/maps/w", "/maps/b.bsp"), job(2, 7, "/o", "/o/c.bsp")];
        assert_eq!(conflicts(&jobs), vec![(0, 1, Conflict::SameWorkDir)]);
        let mut s = Scheduler::new(jobs, 3, 0);
        assert_eq!(s.next().map(|j| j.id), Some(0));
        assert_eq!(s.next().map(|j| j.id), Some(2), "job 1 shares job 0's folder: skipped for now");
        assert_eq!(s.next(), None);
        s.finish(0);
        assert_eq!(s.next().map(|j| j.id), Some(1));
        let same_out = [job(0, 1, "/x", "/out/m.bsp"), job(1, 1, "/y", "/out/m.bsp")];
        assert_eq!(conflict(&same_out[0], &same_out[1]), Some(Conflict::SameOutput));
    }

    #[test]
    fn ram_cap_holds_jobs_back_but_a_lone_job_always_runs() {
        let mut big = job(0, 9, "/a", "/a/a.bsp");
        big.ram_mb = 6000;
        let mut small = job(1, 1, "/b", "/b/b.bsp");
        small.ram_mb = 3000;
        let mut s = Scheduler::new(vec![big, small], 2, 8000);
        assert_eq!(s.next().map(|j| j.id), Some(0), "over nothing: runs");
        assert_eq!(s.next(), None, "6000 + 3000 > 8000");
        s.finish(0);
        assert_eq!(s.next().map(|j| j.id), Some(1));
    }

    #[test]
    fn gpu_token_lets_one_gpu_step_run_at_a_time() {
        let gates = Gates::new();
        let cancel = AtomicBool::new(false);
        let inside = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let cpu_peak = AtomicUsize::new(0);
        let cpu_inside = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    {
                        let _g = gates.acquire(StepResource::Cpu, &cancel).expect("cpu");
                        let n = cpu_inside.fetch_add(1, Ordering::SeqCst) + 1;
                        cpu_peak.fetch_max(n, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(60));
                        cpu_inside.fetch_sub(1, Ordering::SeqCst);
                    }
                    let _g = gates.acquire(StepResource::Gpu, &cancel).expect("gpu");
                    let n = inside.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(n, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(20));
                    inside.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        assert_eq!(peak.load(Ordering::SeqCst), 1, "GPU steps never overlap");
        assert!(cpu_peak.load(Ordering::SeqCst) > 1, "CPU steps overlap");
    }

    #[test]
    fn a_cancelled_wait_for_a_token_gives_up() {
        let gates = Gates::new();
        let cancel = AtomicBool::new(false);
        let held = gates.acquire(StepResource::Serial, &cancel).expect("free");
        cancel.store(true, Ordering::Relaxed);
        assert!(gates.acquire(StepResource::Serial, &cancel).is_none());
        drop(held);
        let fresh = AtomicBool::new(false);
        assert!(gates.acquire(StepResource::Serial, &fresh).is_some(), "released on drop");
    }

    #[test]
    fn copies_to_the_maps_folder_and_launches_are_serial() {
        let copy = Step::copy(StepKind::CopyToMaps, "a.bsp".into(), "maps/a.bsp".into());
        assert_eq!(resource_of(&copy), StepResource::Serial);
        let launch = Step::new(StepKind::LaunchGame, "game.exe", vec![]);
        assert_eq!(resource_of(&launch), StepResource::Serial);
        let mut rad = Step::new(StepKind::Rad, "rad.exe", vec![]);
        assert_eq!(resource_of(&rad), StepResource::Cpu);
        rad.resource = StepResource::Gpu;
        assert_eq!(resource_of(&rad), StepResource::Gpu);
    }

    #[test]
    fn one_failure_does_not_stop_the_others_and_jobs_overlap() {
        let jobs: Vec<JobSpec> =
            (0..5).map(|i| job(i, (10 - i) as u64, &format!("/w{i}"), &format!("/o/{i}.bsp"))).collect();
        let cancel = AtomicBool::new(false);
        let live = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let t0 = Instant::now();
        let out = run_jobs(jobs, 2, 0, &cancel, |j, slot| {
            assert!(slot < 2);
            let n = live.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(n, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(80));
            live.fetch_sub(1, Ordering::SeqCst);
            assert!(j.id != 1, "job 1 crashes");
            j.id % 2 == 0
        });
        assert_eq!(out.len(), 5);
        assert!(out.iter().any(|(id, r)| *id == 1 && r.is_none()), "the crash is a failure");
        assert_eq!(out.iter().filter(|(_, r)| r.is_some()).count(), 4, "the others all ran");
        assert_eq!(peak.load(Ordering::SeqCst), 2);
        assert!(t0.elapsed() < Duration::from_millis(5 * 80), "ran side by side");
    }

    #[test]
    fn cancel_skips_jobs_that_did_not_start() {
        let jobs: Vec<JobSpec> = (0..4).map(|i| job(i, 1, &format!("/w{i}"), &format!("/o/{i}"))).collect();
        let cancel = AtomicBool::new(false);
        let out = run_jobs(jobs, 1, 0, &cancel, |_, _| {
            cancel.store(true, Ordering::Relaxed);
        });
        assert_eq!(out.len(), 4);
        assert_eq!(out.iter().filter(|(_, r)| r.is_some()).count(), 1);
    }

    #[test]
    fn auto_picks_from_cores_and_memory() {
        assert_eq!(auto_jobs(4, 16_000), 1);
        assert_eq!(auto_jobs(8, 16_384), 2);
        assert_eq!(auto_jobs(16, 8_192), 2, "memory limits");
        assert_eq!(auto_jobs(64, 128_000), 4, "at most 4");
        assert_eq!(auto_jobs(2, 0), 1);
        assert_eq!(resolve_jobs(3), 3);
        assert_eq!(resolve_jobs(1), 1);
    }

    #[test]
    fn summary_lists_every_map() {
        let t = summary_table(
            &[
                SummaryRow { map: "big".into(), result: "ok".into(), ms: Some(65_000) },
                SummaryRow { map: "tiny".into(), result: "failed".into(), ms: None },
            ],
            70_000,
        );
        assert!(t.contains("big ") && t.contains("1m05s") && t.contains("tiny"), "{t}");
        assert!(t.contains("wall clock: 1m10s"), "{t}");
    }
}

#[cfg(test)]
mod worker_slot_tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn spec(id: usize, weight: u64) -> JobSpec {
        JobSpec { id, weight, work_dir: format!("w{id}").into(), output: format!("o{id}").into(), ram_mb: 0 }
    }

    #[test]
    fn the_strongest_free_slot_is_picked() {
        let s = [10, 50, 30];
        assert_eq!(pick_slot(&[false, false, false], &s, &|_| true), Some(1));
        assert_eq!(pick_slot(&[false, true, false], &s, &|_| true), Some(2));
        assert_eq!(pick_slot(&[false, false, false], &s, &|i| i != 1), Some(2));
        assert_eq!(pick_slot(&[true, true, true], &s, &|_| true), None);
    }

    #[test]
    fn the_biggest_map_goes_to_the_strongest_machine() {
        let jobs = vec![spec(0, 10), spec(1, 1000), spec(2, 100)];
        let placed = std::sync::Mutex::new(Vec::new());
        // One slot each: slot 1 is the strongest.
        let r = run_jobs_on(jobs, &[5, 100, 20], &|_| true, 0, &AtomicBool::new(false), |j, slot| {
            placed.lock().unwrap().push((j.id, slot));
            std::thread::sleep(std::time::Duration::from_millis(50));
        });
        assert_eq!(r.len(), 3);
        let placed = placed.into_inner().unwrap();
        assert!(placed.contains(&(1, 1)), "{placed:?}");
    }

    #[test]
    fn a_dead_slot_takes_no_more_jobs() {
        let jobs: Vec<JobSpec> = (0..6).map(|i| spec(i, 10)).collect();
        let dead = AtomicBool::new(false);
        let r = run_jobs_on(
            jobs,
            &[1, 100],
            &|i| i == 0 || !dead.load(Ordering::Relaxed),
            0,
            &AtomicBool::new(false),
            |_, slot| {
                if slot == 1 {
                    dead.store(true, Ordering::Relaxed);
                }
                slot
            },
        );
        assert_eq!(r.len(), 6);
        assert_eq!(r.iter().filter(|(_, s)| *s == Some(1)).count(), 1, "slot 1 ran one job then died");
    }
}
