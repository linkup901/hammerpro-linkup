use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::Duration;

use egui::{RichText, Ui};
use hp_app::settings::{CompilePresetSetting, CompileSettings, Settings};
use hp_app::{AppState, Severity, t, tf, theme};
use hp_compile::CompileEvent;
use hp_compile::parallel::{self, JobSpec, SummaryRow};

use super::plan::{self, PrepInput};
use super::snapshot::{self, used_assets};
use super::workers::{self, Pool};
use crate::util::{fmt_duration_ms, icon_title};

const MAX_VMF_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum RowStatus {
    Waiting,
    Running { step: String, fraction: f32 },
    Done { ms: u64 },
    Failed(String),
    Cancelled,
}

#[derive(Clone, Debug)]
struct Row {
    vmf: PathBuf,
    preset: CompilePresetSetting,
    status: RowStatus,
}

pub enum BatchEvent {
    Row(usize, RowStatus),
    Summary(String),
    Done,
}

/// One map of a batch compile.
#[derive(Clone, Debug)]
pub struct BatchJob {
    pub vmf: PathBuf,
    pub preset: CompilePresetSetting,
}

/// What a whole batch gave.
#[derive(Clone, Debug)]
pub struct BatchReport {
    pub statuses: Vec<RowStatus>,
    pub summary: String,
    pub wall_ms: u64,
    pub jobs: usize,
    pub summary_file: Option<PathBuf>,
}

pub(crate) struct BatchDialog {
    rows: Vec<Row>,
    worker: Option<(Receiver<BatchEvent>, Arc<AtomicBool>)>,
    pick: Option<Receiver<Option<Vec<PathBuf>>>>,
    copy_to_maps: bool,
    summary: Option<String>,
    /// CSEET compile workers: the cloud estimate being asked, then waiting for a yes.
    estimating: Option<Receiver<Result<workers::Confirmed, String>>>,
    confirm: Option<Result<workers::Confirmed, String>>,
    /// What the workers said while the batch runs (renting, setup).
    messages: Arc<std::sync::Mutex<Vec<String>>>,
}

impl Default for BatchDialog {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            worker: None,
            pick: None,
            copy_to_maps: true,
            summary: None,
            estimating: None,
            confirm: None,
            messages: Arc::default(),
        }
    }
}

impl BatchDialog {
    pub(crate) fn is_running(&self) -> bool {
        self.worker.is_some()
    }

    pub(crate) fn cancel(&mut self) {
        if let Some((_, cancel)) = &self.worker {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        self.poll(state);
        if self.worker.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        if !state.runtime.compile.show_batch {
            return;
        }
        let mut open = true;
        hp_app::chrome::Window::new(icon_title("📋", t!("compile.batch.title")))
            .id(egui::Id::unique("hp_compile_batch"))
            .open(&mut open)
            .default_size([640.0, 360.0])
            .resizable(true)
            .show(ctx, |ui| self.ui(ui, state));
        if !open {
            state.runtime.compile.show_batch = false;
        }
    }

    fn poll(&mut self, state: &mut AppState) {
        if let Some(rx) = &self.estimating {
            match rx.try_recv() {
                Ok(r) => {
                    self.confirm = Some(r);
                    self.estimating = None;
                }
                Err(TryRecvError::Disconnected) => self.estimating = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.pick {
            match rx.try_recv() {
                Ok(picked) => {
                    for p in picked.unwrap_or_default() {
                        if !self.rows.iter().any(|r| super::same_file(&r.vmf, &p)) {
                            let preset = state.settings.compile.preset;
                            self.rows.push(Row { vmf: p, preset, status: RowStatus::Waiting });
                        }
                    }
                    self.pick = None;
                }
                Err(TryRecvError::Disconnected) => self.pick = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let Some((rx, _)) = &self.worker else { return };
        let mut done = false;
        loop {
            match rx.try_recv() {
                Ok(BatchEvent::Row(i, status)) => {
                    if let Some(r) = self.rows.get_mut(i) {
                        r.status = status;
                    }
                }
                Ok(BatchEvent::Summary(s)) => self.summary = Some(s),
                Ok(BatchEvent::Done) | Err(TryRecvError::Disconnected) => {
                    done = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if done {
            self.worker = None;
            let failed = self.rows.iter().filter(|r| matches!(r.status, RowStatus::Failed(_))).count();
            let ok = self.rows.iter().filter(|r| matches!(r.status, RowStatus::Done { .. })).count();
            let severity = if failed > 0 { Severity::Warning } else { Severity::Success };
            state.notify(severity, tf!("compile.batch.finished", ok, failed));
        }
    }

    fn ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        let running = self.worker.is_some();
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!running && self.pick.is_none(), egui::Button::new(t!("compile.batch.add"))).clicked() {
                self.pick_maps(ui.ctx(), state);
            }
            if ui.add_enabled(!running, egui::Button::new(t!("compile.batch.clear_done"))).clicked() {
                self.rows.retain(|r| !matches!(r.status, RowStatus::Done { .. }));
            }
            ui.checkbox(&mut self.copy_to_maps, t!("compile.copy_to_maps"));
        });
        ui.add_enabled_ui(!running, |ui| {
            let before = (state.settings.compile.parallel_jobs, state.settings.compile.parallel_ram_cap_mb);
            parallel_row(ui, &mut state.settings.compile, "hp_compile_batch_parallel");
            if before != (state.settings.compile.parallel_jobs, state.settings.compile.parallel_ram_cap_mb) {
                state.settings_dirty = true;
            }
        });
        let wset = &state.settings.compile.workers;
        if wset.any_remote() {
            let mut parts = Vec::new();
            if wset.use_this_pc {
                parts.push(t!("compile.workers.this_pc").to_owned());
            }
            if wset.lan_enabled {
                parts.push(tf!("compile.workers.n_lan", wset.lan.iter().filter(|w| w.enabled).count()));
            }
            if wset.cloud.enabled {
                parts.push(tf!("compile.workers.cloud_up_to", wset.cloud.max_machines, format!("{:.2}", wset.cloud.cap_usd)));
            }
            ui.label(RichText::new(tf!("compile.workers.summary", parts.join(" + "))).weak());
        }
        if running {
            let msgs = self.messages.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(last) = msgs.last() {
                ui.label(RichText::new(last.as_str()).weak());
            }
        }
        ui.separator();
        let mut remove = None;
        let below = if self.summary.is_some() { 150.0 } else { 40.0 };
        egui::ScrollArea::vertical()
            .id_salt("hp_compile_batch_rows")
            .max_height((ui.available_height() - below).max(60.0))
            .show(ui, |ui| {
                egui::Grid::new("hp_compile_batch_grid").num_columns(4).striped(true).spacing([10.0, 4.0]).show(
                    ui,
                    |ui| {
                        for (i, row) in self.rows.iter_mut().enumerate() {
                            let name =
                                row.vmf.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                            ui.label(name).on_hover_text(row.vmf.display().to_string());
                            ui.add_enabled_ui(!running, |ui| {
                                egui::ComboBox::from_id_salt(("hp_compile_batch_preset", i))
                                    .selected_text(preset_name(row.preset))
                                    .show_ui(ui, |ui| {
                                        for p in [
                                            CompilePresetSetting::Draft,
                                            CompilePresetSetting::Normal,
                                            CompilePresetSetting::Final,
                                        ] {
                                            ui.selectable_value(&mut row.preset, p, preset_name(p));
                                        }
                                    });
                            });
                            match &row.status {
                                RowStatus::Waiting => ui.label(RichText::new(t!("compile.status.pending")).weak()),
                                RowStatus::Running { step, fraction } => ui.add(
                                    hp_app::widgets::progress_bar(*fraction).desired_width(180.0).text(step.as_str()),
                                ),
                                RowStatus::Done { ms } => ui.label(
                                    RichText::new(tf!("compile.batch.done", fmt_duration_ms(*ms)))
                                        .color(theme::success()),
                                ),
                                RowStatus::Failed(e) => ui
                                    .label(RichText::new(t!("compile.status.failed")).color(theme::error()))
                                    .on_hover_text(e.as_str()),
                                RowStatus::Cancelled => ui.label(RichText::new(t!("compile.cancelled")).weak()),
                            };
                            if ui
                                .add_enabled(!running, egui::Button::new("✖").small())
                                .on_hover_text(t!("common.remove"))
                                .clicked()
                            {
                                remove = Some(i);
                            }
                            ui.end_row();
                        }
                    },
                );
            });
        if let Some(i) = remove {
            self.rows.remove(i);
        }
        if let Some(summary) = &self.summary {
            egui::CollapsingHeader::new(t!("compile.batch.summary")).id_salt("hp_compile_batch_summary").show(
                ui,
                |ui| {
                    egui::ScrollArea::both().id_salt("hp_compile_batch_summary_text").max_height(110.0).show(ui, |ui| {
                        ui.label(RichText::new(summary.as_str()).monospace());
                    });
                },
            );
        }
        ui.separator();
        let mut start: Option<Option<workers::Confirmed>> = None;
        if let Some(c) = &self.confirm {
            let mut close = false;
            ui.group(|ui| match c {
                Ok(c) => {
                    ui.label(tf!(
                        "compile.workers.estimate",
                        format!("{:.2}", c.estimate.total_usd),
                        c.estimate.machines,
                        format!("{:.2}", c.estimate.cap_usd)
                    ));
                    if !c.estimate.over_cap.is_empty() {
                        ui.label(RichText::new(tf!("compile.workers.stay_here", c.estimate.over_cap.join(", "))).weak());
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(c.estimate.machines > 0, egui::Button::new(t!("compile.workers.confirm"))).clicked() {
                            start = Some(Some(workers::Confirmed { estimate: c.estimate.clone(), offers: c.offers.clone() }));
                        }
                        if ui.button(t!("compile.workers.no_cloud")).clicked() {
                            start = Some(None);
                        }
                        if ui.button(t!("common.cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Err(e) => {
                    ui.label(RichText::new(e.as_str()).color(theme::error()));
                    ui.horizontal(|ui| {
                        if ui.button(t!("compile.workers.no_cloud")).clicked() {
                            start = Some(None);
                        }
                        if ui.button(t!("common.cancel")).clicked() {
                            close = true;
                        }
                    });
                }
            });
            if close {
                self.confirm = None;
            }
        }
        if let Some(cloud) = start {
            self.confirm = None;
            self.run(ui.ctx(), state, cloud);
        }
        ui.horizontal(|ui| {
            if running {
                if ui.button(format!("⏹ {}", t!("common.cancel"))).clicked() {
                    self.cancel();
                }
            } else if self.estimating.is_some() {
                ui.spinner();
                ui.label(t!("compile.workers.estimating"));
            } else if ui
                .add_enabled(
                    !self.rows.is_empty() && self.confirm.is_none(),
                    egui::Button::new(format!("▶ {}", t!("compile.batch.run"))),
                )
                .clicked()
            {
                if state.settings.compile.workers.cloud.enabled {
                    self.estimate(ui.ctx(), state);
                } else {
                    self.run(ui.ctx(), state, None);
                }
            }
            ui.label(RichText::new(tf!("compile.batch.count", self.rows.len())).weak());
        });
    }

    fn pick_maps(&mut self, ctx: &egui::Context, state: &AppState) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let dir = state.doc.path().and_then(Path::parent).map(Path::to_path_buf);
        let filter = t!("compile.batch.vmf_filter").to_owned();
        let spawned = std::thread::Builder::new().name("hp-compile-batch-pick".into()).spawn(move || {
            let mut d = rfd::FileDialog::new().add_filter(filter, &["vmf"]);
            if let Some(dir) = dir {
                d = d.set_directory(dir);
            }
            let _ = tx.send(d.pick_files());
            ctx.request_repaint();
        });
        if spawned.is_ok() {
            self.pick = Some(rx);
        }
    }

    /// Asks Vast for prices for the maps to compile (nothing is rented); the answer waits for a yes.
    fn estimate(&mut self, ctx: &egui::Context, state: &AppState) {
        let jobs: Vec<BatchJob> = self
            .rows
            .iter()
            .filter(|r| !matches!(r.status, RowStatus::Done { .. }))
            .map(|r| BatchJob { vmf: r.vmf.clone(), preset: r.preset })
            .collect();
        let cloud = state.settings.compile.workers.cloud.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("hp-compile-cloud-estimate".into()).spawn(move || {
            let r = workers::cloud_estimate(&cloud, &workers::map_costs(&jobs))
                .map(|(estimate, offers)| workers::Confirmed { estimate, offers });
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        if spawned.is_ok() {
            self.estimating = Some(rx);
        }
    }

    fn run(&mut self, ctx: &egui::Context, state: &AppState, cloud: Option<workers::Confirmed>) {
        self.messages.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
        let messages = Arc::clone(&self.messages);
        for r in &mut self.rows {
            if !matches!(r.status, RowStatus::Done { .. }) {
                r.status = RowStatus::Waiting;
            }
        }
        self.summary = None;
        let picked: Vec<(usize, BatchJob)> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.status == RowStatus::Waiting)
            .map(|(i, r)| (i, BatchJob { vmf: r.vmf.clone(), preset: r.preset }))
            .collect();
        let mut settings = state.settings.compile.clone();
        settings.launch_game = false;
        settings.copy_to_maps = self.copy_to_maps;
        let root = super::game_root(state);
        let fs = state.assets.fs().cloned();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let c2 = Arc::clone(&cancel);
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new().name("hp-compile-batch".into()).spawn(move || {
            let (rows, jobs): (Vec<usize>, Vec<BatchJob>) = picked.into_iter().unzip();
            let (inner_tx, inner_rx) = mpsc::channel::<BatchEvent>();
            let fwd_tx = tx.clone();
            let fwd_repaint = repaint.clone();
            let forward = std::thread::spawn(move || {
                for ev in inner_rx {
                    let ev = match ev {
                        BatchEvent::Row(i, s) => BatchEvent::Row(rows.get(i).copied().unwrap_or(i), s),
                        other => other,
                    };
                    let _ = fwd_tx.send(ev);
                    fwd_repaint.request_repaint();
                }
            });
            let report = if settings.workers.any_remote() {
                let say = move |m: String| {
                    log::info!("workers: {m}");
                    messages.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(m);
                };
                workers::run_batch_on_workers(&jobs, &settings, root, fs, &c2, &inner_tx, Some(&repaint), cloud, &say).batch
            } else {
                run_batch(&jobs, &settings, root, fs, &c2, &inner_tx, Some(&repaint))
            };
            log::info!("batch compile ({} at once):\n{}", report.jobs, report.summary);
            let _ = inner_tx.send(BatchEvent::Summary(report.summary));
            drop(inner_tx);
            let _ = forward.join();
            let _ = tx.send(BatchEvent::Done);
            repaint.request_repaint();
        });
        if spawned.is_ok() {
            self.worker = Some((rx, cancel));
        }
    }
}

/// The "Parallel jobs" choice: 1 (one map after another), 2 to 4, or Auto. True when changed.
pub(crate) fn parallel_combo(ui: &mut Ui, s: &mut CompileSettings, salt: &str) -> bool {
    let label = |n: u32| -> String {
        match n {
            0 => tf!("compile.parallel_auto_n", parallel::resolve_jobs(0)),
            1 => t!("compile.parallel_one").to_owned(),
            n => tf!("compile.parallel_n", n),
        }
    };
    let before = s.parallel_jobs;
    egui::ComboBox::from_id_salt(salt)
        .selected_text(label(s.parallel_jobs))
        .show_ui(ui, |ui| {
            for n in [1, 2, 3, 4, 0] {
                ui.selectable_value(&mut s.parallel_jobs, n, label(n));
            }
        })
        .response
        .on_hover_text(t!("compile.parallel_tip"));
    s.parallel_jobs != before
}

/// The Parallel jobs choice and the memory cap, without a label (Settings > Compile).
pub fn parallel_jobs_ui(ui: &mut Ui, s: &mut CompileSettings) {
    ui.vertical(|ui| {
        ui.horizontal_wrapped(|ui| {
            parallel_combo(ui, s, "hp_settings_parallel");
            ui.add_enabled_ui(s.parallel_jobs != 1, |ui| {
                ui.label(t!("compile.parallel_ram_cap"));
                ui.add(egui::DragValue::new(&mut s.parallel_ram_cap_mb).range(0..=1_048_576).speed(256.0).suffix(" MB"))
                    .on_hover_text(t!("compile.parallel_ram_cap_tip"));
            });
        });
        super::workers_ui::workers_section(ui, s);
    });
}

/// The batch row of the compile options: parallel jobs and the memory cap.
pub(crate) fn parallel_row(ui: &mut Ui, s: &mut CompileSettings, salt: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(t!("compile.parallel"));
        parallel_combo(ui, s, salt);
        ui.add_enabled_ui(s.parallel_jobs != 1, |ui| {
            ui.label(t!("compile.parallel_ram_cap"));
            ui.add(egui::DragValue::new(&mut s.parallel_ram_cap_mb).range(0..=1_048_576).speed(256.0).suffix(" MB"))
                .on_hover_text(t!("compile.parallel_ram_cap_tip"));
        });
    });
}

fn preset_name(p: CompilePresetSetting) -> &'static str {
    match p {
        CompilePresetSetting::Draft => t!("compile.preset.draft"),
        CompilePresetSetting::Normal => t!("compile.preset.normal"),
        CompilePresetSetting::Final => t!("compile.preset.final"),
        CompilePresetSetting::Custom => t!("compile.preset.custom"),
    }
}

/// CSEET compile workers: the last successful compile time of a map here, ms.
pub(crate) fn last_compile_time(vmf: &Path) -> Option<u64> {
    last_compile_ms(vmf)
}

fn last_compile_ms(vmf: &Path) -> Option<u64> {
    let abs = std::path::absolute(vmf).unwrap_or_else(|_| vmf.to_path_buf());
    let file = super::history_file(&hp_app::sidecar::map_key(Some(&abs)));
    hp_compile::history::load(&file).iter().rev().find(|e| e.success).map(|e| e.total_ms)
}

/// The scheduler's view of each job: work folder, output, expected cost (last compile time when every map has one,
/// else file size), memory estimate.
pub(crate) fn job_specs(jobs: &[BatchJob], s: &CompileSettings) -> Vec<JobSpec> {
    let times: Vec<Option<u64>> = jobs.iter().map(|j| last_compile_ms(&j.vmf)).collect();
    let all_timed = times.iter().all(Option::is_some);
    jobs.iter()
        .enumerate()
        .map(|(id, j)| {
            let size = std::fs::metadata(&j.vmf).map(|m| m.len()).unwrap_or(0);
            let untitled = Settings::cache_dir().join("untitled");
            let target = snapshot::target_for(Some(&j.vmf), false, &untitled, s.bsp_beside_vmf).ok();
            let (work_dir, mut output) = match &target {
                Some(t) => {
                    let bsp = format!("{}.bsp", t.name);
                    let out = match t.source.as_deref().and_then(Path::parent) {
                        Some(dir) if s.bsp_beside_vmf => dir.join(&bsp),
                        _ => t.build_dir.join(&bsp),
                    };
                    (t.build_dir.clone(), out)
                }
                None => (j.vmf.clone(), j.vmf.with_extension("bsp")),
            };
            if s.copy_to_maps
                && let Some(name) = output.file_name()
            {
                output = Path::new("<game maps folder>").join(name);
            }
            JobSpec {
                id,
                weight: if all_timed { times[id].unwrap_or(0) } else { size },
                work_dir,
                output,
                ram_mb: if s.parallel_ram_cap_mb > 0 { parallel::estimate_ram_mb(size) } else { 0 },
            }
        })
        .collect()
}

fn map_label(vmf: &Path) -> String {
    vmf.file_name().map_or_else(|| vmf.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// Compiles every job, `settings.parallel_jobs` at a time (see [`hp_compile::parallel`]). Row events carry job
/// indices. Each job writes its log beside its build files; the summary is also saved in the cache folder.
pub fn run_batch(
    jobs: &[BatchJob],
    settings: &CompileSettings,
    root: Option<PathBuf>,
    fs: Option<hp_fs::GameFs>,
    cancel: &AtomicBool,
    tx: &Sender<BatchEvent>,
    repaint: Option<&egui::Context>,
) -> BatchReport {
    run_batch_with(jobs, settings, root, fs, cancel, tx, repaint, &Pool::default())
}

/// CSEET compile workers: [`run_batch`] with the slots of other machines besides this PC's (see
/// [`super::workers`]). Big maps go to the strongest slots; a worker that drops out has its map compiled here.
#[allow(clippy::too_many_arguments)]
pub fn run_batch_with(
    jobs: &[BatchJob],
    settings: &CompileSettings,
    root: Option<PathBuf>,
    fs: Option<hp_fs::GameFs>,
    cancel: &AtomicBool,
    tx: &Sender<BatchEvent>,
    repaint: Option<&egui::Context>,
    pool: &Pool,
) -> BatchReport {
    let t0 = std::time::Instant::now();
    let specs = job_specs(jobs, settings);
    let local_slots = if settings.workers.use_this_pc || pool.is_empty() {
        parallel::resolve_jobs(settings.parallel_jobs).min(jobs.len().max(1))
    } else {
        0
    };
    let local_strength = hp_workers::WorkerInfo::local("", u32::try_from(local_slots.max(1)).unwrap_or(1)).strength();
    // With This PC off, one slot here still takes the maps no worker is left for (drop-outs, used-up cloud machines).
    let fallback = usize::from(local_slots == 0);
    let strengths: Vec<u64> = std::iter::repeat_n(local_strength, local_slots)
        .chain(pool.slots.iter().map(|s| s.strength))
        .chain(std::iter::repeat_n(0, fallback))
        .collect();
    let slots = strengths.len().max(1);
    let remote_end = local_slots + pool.slots.len();
    let usable = |i: usize| {
        if i < local_slots {
            true
        } else if i < remote_end {
            pool.usable(i - local_slots)
        } else {
            (0..pool.slots.len()).all(|k| !pool.usable(k))
        }
    };
    let ran_on: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(vec![String::new(); jobs.len()]);
    let mut notes = Vec::new();
    if slots > 1 {
        for (a, b, why) in parallel::conflicts(&specs) {
            let what = match why {
                parallel::Conflict::SameWorkDir => "share a work folder",
                parallel::Conflict::SameOutput => "write the same output file",
            };
            notes.push(format!(
                "warning: {} and {} {what}: they run one after the other.",
                map_label(&jobs[a].vmf),
                map_label(&jobs[b].vmf)
            ));
        }
    }
    let gates = (slots > 1).then(hp_compile::Gates::new);
    let results = parallel::run_jobs_on(specs, &strengths, &usable, u64::from(settings.parallel_ram_cap_mb), cancel, |spec, slot| {
        let job = &jobs[spec.id];
        if cancel.load(Ordering::Relaxed) {
            return (RowStatus::Cancelled, None);
        }
        let mut s = settings.clone();
        plan::apply_preset(&mut s, job.preset);
        let remote = slot.checked_sub(local_slots).filter(|k| *k < pool.slots.len()).map(|k| (pool, k));
        let ctx = JobCtx { slot, gates: gates.clone(), tx, row: spec.id, repaint, remote, ran_on: Some(&ran_on) };
        let (status, log) = compile_one(&job.vmf, s, root.clone(), fs.clone(), cancel, &ctx);
        let _ = tx.send(BatchEvent::Row(spec.id, status.clone()));
        if let Some(r) = repaint {
            r.request_repaint();
        }
        (status, log)
    });
    let mut statuses = vec![RowStatus::Cancelled; jobs.len()];
    let mut logs: Vec<Option<PathBuf>> = vec![None; jobs.len()];
    for (id, r) in results {
        match r {
            Some((status, log)) => {
                statuses[id] = status;
                logs[id] = log;
            }
            None if cancel.load(Ordering::Relaxed) => {
                let _ = tx.send(BatchEvent::Row(id, RowStatus::Cancelled));
            }
            None => {
                statuses[id] = RowStatus::Failed("the compile thread crashed".to_owned());
                let _ = tx.send(BatchEvent::Row(id, statuses[id].clone()));
            }
        }
    }
    let wall_ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
    let rows: Vec<SummaryRow> = jobs
        .iter()
        .zip(&statuses)
        .map(|(j, st)| {
            let (result, ms) = match st {
                RowStatus::Done { ms } => ("ok".to_owned(), Some(*ms)),
                RowStatus::Failed(e) => {
                    let first = e.lines().next().unwrap_or("").chars().take(70).collect::<String>();
                    (if first.is_empty() { "failed".to_owned() } else { format!("failed: {first}") }, None)
                }
                RowStatus::Cancelled => ("cancelled".to_owned(), None),
                RowStatus::Waiting | RowStatus::Running { .. } => ("not run".to_owned(), None),
            };
            SummaryRow { map: map_label(&j.vmf), result, ms }
        })
        .collect();
    let ran_on = ran_on.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    let rows: Vec<SummaryRow> = rows
        .into_iter()
        .zip(&ran_on)
        .map(|(mut r, on)| {
            if !on.is_empty() {
                r.result = format!("{} [{on}]", r.result);
            }
            r
        })
        .collect();
    notes.extend(pool.notes.iter().cloned());
    let mut summary = if pool.is_empty() {
        format!("{} map(s), {} at once\n", jobs.len(), slots)
    } else {
        format!("{} map(s), {} at once ({} here, {} on other machines)\n", jobs.len(), slots, local_slots, pool.slots.len())
    };
    for n in &notes {
        summary.push_str(n);
        summary.push('\n');
    }
    summary.push_str(&parallel::summary_table(&rows, wall_ms));
    for (j, l) in jobs.iter().zip(&logs) {
        if let Some(l) = l {
            summary.push_str(&format!("log {}: {}\n", map_label(&j.vmf), l.display()));
        }
    }
    let dir = Settings::cache_dir().join("compile_batch");
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let file = dir.join(format!("batch-{stamp}.txt"));
    let summary_file = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, &summary)).ok().map(|()| file);
    BatchReport { statuses, summary, wall_ms, jobs: slots, summary_file }
}

struct JobCtx<'a> {
    slot: usize,
    gates: Option<Arc<hp_compile::Gates>>,
    tx: &'a Sender<BatchEvent>,
    row: usize,
    repaint: Option<&'a egui::Context>,
    /// CSEET compile workers: the pool and the slot of it this job runs on (None: this PC).
    remote: Option<(&'a Pool, usize)>,
    /// Where each job ran ("" for this PC), for the summary.
    ran_on: Option<&'a std::sync::Mutex<Vec<String>>>,
}

fn compile_one(
    vmf: &Path,
    settings: CompileSettings,
    root: Option<PathBuf>,
    fs: Option<hp_fs::GameFs>,
    cancel: &AtomicBool,
    cx: &JobCtx<'_>,
) -> (RowStatus, Option<PathBuf>) {
    let t0 = std::time::Instant::now();
    let send = |step: String, fraction: f32| {
        let _ = cx.tx.send(BatchEvent::Row(cx.row, RowStatus::Running { step, fraction }));
        if let Some(r) = cx.repaint {
            r.request_repaint_after(hp_app::widgets::PROGRESS_REPAINT);
        }
    };
    send(t!("compile.preparing").to_owned(), 0.0);
    let target = match snapshot::target_for(
        Some(vmf),
        false,
        &Settings::cache_dir().join("untitled"),
        settings.bsp_beside_vmf,
    ) {
        Ok(t) => t,
        Err(e) => return (RowStatus::Failed(e), None),
    };
    if std::fs::metadata(vmf).map(|m| m.len()).unwrap_or(u64::MAX) > MAX_VMF_BYTES {
        return (RowStatus::Failed(tf!("compile.batch.too_large", vmf.display())), None);
    }
    let mut map = match hp_vmf::load(vmf) {
        Ok(m) => m,
        Err(e) => return (RowStatus::Failed(e.to_string()), None),
    };
    let (materials, models) = used_assets(&map);
    let for_worker = cx.remote.map(|_| (materials.clone(), models.clone()));
    let fs_for_worker = cx.remote.and_then(|_| fs.clone());
    let dir = &target.build_dir;
    if let Err(e) = std::fs::create_dir_all(dir) {
        return (RowStatus::Failed(format!("{}: {e}", dir.display())), None);
    }
    let log_path = dir.join(format!("{}.batch.log", target.name));
    let mut log = std::fs::File::create(&log_path).ok().map(std::io::BufWriter::new);
    let mut write_log = |line: &str| {
        if let Some(f) = log.as_mut() {
            use std::io::Write as _;
            let _ = writeln!(f, "[{:7.1}s] {line}", t0.elapsed().as_secs_f64());
        }
    };
    write_log(&format!("map: {}", vmf.display()));
    let copy = target.vmf();
    let staged = if settings.bsp_beside_vmf {
        if let Some(parent) = target.source.as_deref().and_then(Path::parent) {
            super::compilers::point_instances_at_the_map_folder(&mut map, parent);
        }
        hp_vmf::save_with(&map, &copy, &hp_vmf::SaveOptions { backup: false, sync: false })
            .map(|_| 0)
            .map_err(|e| e.to_string())
    } else {
        std::fs::copy(vmf, &copy).map_err(|e| e.to_string())
    };
    if let Err(e) = staged {
        write_log(&e);
        return (RowStatus::Failed(format!("{}: {e}", copy.display())), Some(log_path));
    }
    let output_settings = settings.clone();
    let history = settings.history;
    let preset_label = format!("{:?}", settings.preset).to_lowercase();
    let suffix = if cx.slot == 0 { String::new() } else { format!("_job{}", cx.slot) };
    let out = plan::prepare(PrepInput {
        vmf: copy,
        settings,
        gmod_root: root,
        fs,
        materials,
        models,
        roots: snapshot::pack_roots(&map),
        cache_dir: Settings::cache_dir().join(format!("pack{suffix}")),
        content_dir: Settings::cache_dir().join(format!("compile_content{suffix}")),
    });
    for (_, m) in &out.messages {
        write_log(m);
    }
    let (mut plan, workdir) = match out.result {
        Ok(p) => p,
        Err(e) => {
            write_log(&e);
            return (RowStatus::Failed(e), Some(log_path));
        }
    };
    snapshot::publish_bsp_step(&mut plan, &target, &output_settings);
    if let (Some((pool, k)), Some((materials, models))) = (cx.remote, &for_worker) {
        match remote_half(&mut plan, &map, fs_for_worker.as_ref(), target.source.as_deref(), (materials, models), pool, k, cancel, cx, &mut write_log) {
            RemoteResult::Done => {
                if let Some(r) = cx.ran_on
                    && let Some(slot) = pool.slots.get(k)
                {
                    let mut g = r.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    g[cx.row].clone_from(&slot.label);
                }
            }
            RemoteResult::Local => {}
            RemoteResult::Stop(status) => return (status, Some(log_path)),
        }
        if plan.enabled_steps().next().is_none() {
            let ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
            write_log(&format!("finished: success=true (on a worker) ms={ms}"));
            return (RowStatus::Done { ms }, Some(log_path));
        }
    }
    if cx.gates.is_some() {
        plan.gates = hp_compile::SharedGates(cx.gates.clone());
    }
    let steps = plan.steps.len().max(1) as f32;
    let kinds: Vec<hp_compile::StepKind> = plan.steps.iter().map(|s| s.kind).collect();
    let modes = plan.modes;
    let handle = hp_compile::start(plan, &workdir);
    let mut current = 0usize;
    let mut last_error = String::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            handle.cancel();
        }
        match handle.events.recv_timeout(Duration::from_millis(100)) {
            Ok(CompileEvent::StepStarted { index, kind, command_line }) => {
                current = index;
                write_log(&format!("== {} ==\n{command_line}", kind.english()));
                send(super::step_name(kind).to_owned(), index as f32 / steps);
            }
            Ok(CompileEvent::Log { line, .. }) => write_log(&line),
            Ok(CompileEvent::Progress { step, fraction, .. }) => {
                let kind = kinds.get(step).copied().unwrap_or(hp_compile::StepKind::Custom);
                send(super::step_name(kind).to_owned(), (current as f32 + fraction) / steps);
            }
            Ok(CompileEvent::Notice { notice, .. }) => {
                let text = super::notice_text(&notice);
                write_log(&text);
                if notice.severity() == hp_compile::Severity::Error {
                    last_error = text;
                }
            }
            Ok(CompileEvent::Finished { success, cancelled, leaked, total_ms }) => {
                handle.wait();
                let ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
                write_log(&format!("finished: success={success} cancelled={cancelled} leaked={leaked} ms={ms}"));
                if history && !cancelled {
                    let entry = hp_compile::history::HistoryEntry {
                        when: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.as_secs()),
                        preset: preset_label,
                        modes,
                        total_ms,
                        success,
                        leaked,
                        background: true,
                        ..Default::default()
                    };
                    let key = hp_app::sidecar::map_key(target.source.as_deref());
                    let _ = hp_compile::history::append(&super::history_file(&key), &entry);
                }
                let status = if cancelled {
                    RowStatus::Cancelled
                } else if success {
                    RowStatus::Done { ms }
                } else if leaked {
                    RowStatus::Failed(t!("compile.batch.leaked").to_owned())
                } else {
                    RowStatus::Failed(last_error)
                };
                return (status, Some(log_path));
            }
            Ok(_) => {}
            Err(mpsc_timeout) if mpsc_timeout.is_timeout() => {}
            Err(_) => return (RowStatus::Failed(t!("compile.err_prep_crashed").to_owned()), Some(log_path)),
        }
    }
}

enum RemoteResult {
    /// The worker compiled it; the rest of the plan runs here.
    Done,
    /// Compile here (cannot be sent, or the worker dropped out).
    Local,
    /// Stop with this status (failed or cancelled on the worker).
    Stop(RowStatus),
}

#[allow(clippy::too_many_arguments)]
fn remote_half(
    plan: &mut hp_compile::CompilePlan,
    map: &hp_vmf::Map,
    fs: Option<&hp_fs::GameFs>,
    source: Option<&Path>,
    (materials, models): (&[String], &[String]),
    pool: &Pool,
    k: usize,
    cancel: &AtomicBool,
    cx: &JobCtx<'_>,
    write_log: &mut dyn FnMut(&str),
) -> RemoteResult {
    let Some(slot) = pool.slots.get(k) else { return RemoteResult::Local };
    let built = match workers::build_job(plan, map, fs, source, materials, models) {
        Ok(b) => b,
        Err(e) => {
            write_log(&format!("worker {}: {e}; compiling on this PC", slot.label));
            return RemoteResult::Local;
        }
    };
    write_log(&format!(
        "worker {} ({}): {} file(s), {:.1} MB",
        slot.label,
        slot.kind,
        built.job.files.len(),
        built.bytes as f64 / 1_048_576.0
    ));
    let send = |step: String, fraction: f32| {
        let _ = cx.tx.send(BatchEvent::Row(cx.row, RowStatus::Running { step, fraction }));
        if let Some(r) = cx.repaint {
            r.request_repaint_after(hp_app::widgets::PROGRESS_REPAINT);
        }
    };
    let steps = built.remote_steps.len().max(1) as f32;
    let mut current = 0usize;
    let out_dir = plan.vmf_path.parent().map_or_else(|| PathBuf::from("."), |d| d.join("worker_out"));
    let _ = std::fs::remove_dir_all(&out_dir);
    let label = slot.label.clone();
    let mut on_event = |ev: hp_workers::client::RemoteEvent| match ev {
        hp_workers::client::RemoteEvent::Uploading { files, bytes } => {
            write_log(&format!("worker {label}: uploading {files} new file(s), {:.1} MB", bytes as f64 / 1_048_576.0));
            send(tf!("compile.workers.uploading", label), 0.0);
        }
        hp_workers::client::RemoteEvent::Started => write_log(&format!("worker {label}: started")),
        hp_workers::client::RemoteEvent::Step(name) => {
            write_log(&format!("== {name} (on {label}) =="));
            send(format!("{label}: {name}"), current as f32 / steps);
            current += 1;
        }
        hp_workers::client::RemoteEvent::Log(line) => write_log(&line),
        hp_workers::client::RemoteEvent::Progress(f) => {
            send(format!("{label}"), (current.saturating_sub(1) as f32 + f) / steps);
        }
    };
    let r = workers::run_on(slot, &built, &out_dir, cancel, &mut on_event);
    match r {
        Ok(o) if o.cancelled => {
            pool.finished(k);
            RemoteResult::Stop(RowStatus::Cancelled)
        }
        Ok(o) if o.success => {
            pool.finished(k);
            match workers::apply_outcome(plan, &built, &o) {
                Ok(()) => {
                    write_log(&format!("worker {}: done in {:.1} s; the rest runs on this PC", slot.label, o.total_ms as f64 / 1000.0));
                    RemoteResult::Done
                }
                Err(e) => {
                    write_log(&format!("worker {}: {e}; compiling on this PC", slot.label));
                    RemoteResult::Local
                }
            }
        }
        Ok(o) => {
            pool.finished(k);
            let _ = workers::apply_outcome(&mut plan.clone(), &built, &o);
            write_log(&format!("worker {}: the compile failed (leaked={})", slot.label, o.leaked));
            RemoteResult::Stop(RowStatus::Failed(if o.leaked {
                t!("compile.batch.leaked").to_owned()
            } else {
                tf!("compile.workers.failed_on", slot.label)
            }))
        }
        Err(e) => {
            pool.mark_dead(k, &e.to_string());
            pool.finished(k);
            write_log(&format!("worker {}: {e}; compiling on this PC", slot.label));
            send(t!("compile.workers.redo_local").to_owned(), 0.0);
            RemoteResult::Local
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cx<'a>(tx: &'a Sender<BatchEvent>, ctx: &'a egui::Context) -> JobCtx<'a> {
        JobCtx { slot: 0, gates: None, tx, row: 0, repaint: Some(ctx), remote: None, ran_on: None }
    }

    #[test]
    fn batch_rows_fail_cleanly_without_a_game() {
        crate::register_translations();
        let dir = crate::test_scratch("compile_batch");
        let vmf = dir.join("gm_batch.vmf");
        std::fs::write(&vmf, "world { \"id\" \"1\" \"classname\" \"worldspawn\" }").expect("vmf");
        let (tx, rx) = mpsc::channel();
        let ctx = egui::Context::default();
        let cancel = AtomicBool::new(false);
        let (status, log) =
            compile_one(&vmf, CompileSettings::default(), Some(dir.join("no_game")), None, &cancel, &cx(&tx, &ctx));
        assert!(matches!(status, RowStatus::Failed(_)), "{status:?}");
        assert!(log.is_some_and(|l| l.is_file()), "a per-map log");
        assert!(rx.try_iter().count() >= 1, "progress was reported");
        assert!(dir.join(snapshot::BUILD_DIR).join("gm_batch.vmf").is_file());
        let (bad, _) =
            compile_one(&dir.join("my map.vmf"), CompileSettings::default(), None, None, &cancel, &cx(&tx, &ctx));
        assert!(matches!(bad, RowStatus::Failed(_)));
    }

    #[test]
    fn parallel_batch_reports_every_map_and_one_failure_does_not_stop_the_rest() {
        crate::register_translations();
        let dir = crate::test_scratch("compile_batch_parallel");
        let mut jobs = Vec::new();
        for (i, name) in ["gm_one", "gm_two", "gm_three"].iter().enumerate() {
            let sub = dir.join(format!("m{i}"));
            std::fs::create_dir_all(&sub).expect("dir");
            let vmf = sub.join(format!("{name}.vmf"));
            std::fs::write(&vmf, "world { \"id\" \"1\" \"classname\" \"worldspawn\" }").expect("vmf");
            jobs.push(BatchJob { vmf, preset: CompilePresetSetting::Draft });
        }
        jobs.push(BatchJob { vmf: dir.join("missing.vmf"), preset: CompilePresetSetting::Draft });
        let s = CompileSettings { parallel_jobs: 2, copy_to_maps: false, history: false, ..CompileSettings::default() };
        let (tx, _rx) = mpsc::channel();
        let cancel = AtomicBool::new(false);
        let report = run_batch(&jobs, &s, Some(dir.join("no_game")), None, &cancel, &tx, None);
        assert_eq!(report.jobs, 2);
        assert_eq!(report.statuses.len(), 4);
        assert!(report.statuses.iter().all(|st| matches!(st, RowStatus::Failed(_))), "{:?}", report.statuses);
        for name in ["gm_one.vmf", "gm_two.vmf", "gm_three.vmf", "missing.vmf"] {
            assert!(report.summary.contains(name), "{}", report.summary);
        }
        assert!(report.summary.contains("wall clock"));
    }

    #[test]
    fn maps_in_one_folder_are_flagged_and_kept_apart() {
        let dir = crate::test_scratch("compile_batch_conflict");
        let a = dir.join("gm_a.vmf");
        let b = dir.join("gm_b.vmf");
        for p in [&a, &b] {
            std::fs::write(p, "world { }").expect("vmf");
        }
        let s = CompileSettings { copy_to_maps: false, bsp_beside_vmf: false, ..CompileSettings::default() };
        let specs = job_specs(
            &[BatchJob { vmf: a, preset: CompilePresetSetting::Draft }, BatchJob {
                vmf: b,
                preset: CompilePresetSetting::Draft,
            }],
            &s,
        );
        assert_eq!(parallel::conflicts(&specs).len(), 1, "{specs:?}");
    }

    #[test]
    fn smoke_batch_window() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        state.runtime.compile.show_batch = true;
        let mut d = BatchDialog::default();
        assert!(d.copy_to_maps);
        d.rows.push(Row {
            vmf: PathBuf::from("C:/maps/gm_a.vmf"),
            preset: CompilePresetSetting::Draft,
            status: RowStatus::Waiting,
        });
        d.rows.push(Row {
            vmf: PathBuf::from("C:/maps/gm_b.vmf"),
            preset: CompilePresetSetting::Final,
            status: RowStatus::Running { step: "Lighting".into(), fraction: 0.5 },
        });
        d.rows.push(Row {
            vmf: PathBuf::from("C:/maps/gm_c.vmf"),
            preset: CompilePresetSetting::Normal,
            status: RowStatus::Failed("x".into()),
        });
        d.summary = Some("map  result  time\n".into());
        hp_app::testing::run_ctx(&mut state, |ctx, state| d.show(ctx, state));
        hp_app::i18n::set_lang(hp_app::i18n::Lang::Fr);
        hp_app::testing::run_ctx(&mut state, |ctx, state| d.show(ctx, state));
        hp_app::i18n::set_lang(hp_app::i18n::Lang::En);
        assert!(state.runtime.compile.show_batch);
    }
}
