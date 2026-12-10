//! CSEET: `hammerpro --batch-compile` compiles several maps without opening the editor, with the same pipeline,
//! settings and parallel scheduler as File > Run > Batch compile, on this PC and the configured compile workers.

use std::io::BufRead as _;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

use hp_app::settings::{CompilePresetSetting, LanWorker, Settings};
use hp_ui_mapping::{BatchEvent, BatchJob, BatchStatus};

pub const ARG: &str = "--batch-compile";

const USAGE: &str = "usage: hammerpro --batch-compile [--jobs N|auto] [--preset draft|normal|final] [--copy|--no-copy] \
[--beside|--no-beside] [--ram-cap MB] [--summary FILE] [--settings FILE] [workers] map.vmf...\n\
  --jobs      maps compiled at the same time on this PC (default: the Parallel jobs setting; auto picks from cores and memory)\n\
  --preset    preset of every map (default: the compile window's preset)\n\
  --copy      copy each BSP into the game's maps folder (default: the setting)\n\
  --beside    save each BSP beside its VMF (default: the setting)\n\
  --ram-cap   start no more maps while their estimated memory would pass this (MB, 0: none)\n\
  --summary   also write the summary table to FILE\n\
  --settings  read the settings from FILE instead of Hammer Pro's own (never written)\n\
workers (default: Settings > Compile > Workers):\n\
  --local             this PC only\n\
  --worker ADDR       also use the worker at ADDR (host or host:port; repeat for more)\n\
  --password-file F   the workers' shared password file\n\
  --no-this-pc        only the workers compile (this PC still packs and copies)\n\
  --cloud             rent Vast.ai machines (--cloud-key-file, --ssh-key-file or the settings)\n\
  --cloud-key-file F  file with the Vast API key\n\
  --ssh-key-file F    SSH private key for the machines\n\
  --cloud-cap USD     spending cap of this batch (default: the setting, $3)\n\
  --cloud-machines N  machines at most (default: the setting, 4)\n\
  --cloud-max-dph USD price limit per hour of a machine\n\
  --yes               accept the cloud estimate without asking\n\
  --estimate-only     print the cloud estimate and stop (nothing is rented)\n\
  --cloud-report F    write the cloud report (instances, seconds, spend) as JSON\n\
The game is never launched. Exit code 0 when every map compiled.";

#[derive(Debug, Default, PartialEq)]
struct Options {
    maps: Vec<PathBuf>,
    jobs: Option<u32>,
    preset: Option<CompilePresetSetting>,
    copy: Option<bool>,
    beside: Option<bool>,
    ram_cap: Option<u32>,
    summary: Option<PathBuf>,
    settings: Option<PathBuf>,
    local: bool,
    workers: Vec<String>,
    password_file: Option<PathBuf>,
    no_this_pc: bool,
    cloud: bool,
    cloud_key_file: Option<PathBuf>,
    ssh_key_file: Option<PathBuf>,
    cloud_cap: Option<f64>,
    cloud_machines: Option<u32>,
    cloud_max_dph: Option<f64>,
    yes: bool,
    estimate_only: bool,
    cloud_report: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match a.as_str() {
            "--jobs" => {
                let v = value("--jobs")?;
                o.jobs = Some(if v.eq_ignore_ascii_case("auto") {
                    0
                } else {
                    v.parse::<u32>().ok().filter(|n| (1..=8).contains(n)).ok_or("--jobs takes 1 to 8 or auto")?
                });
            }
            "--preset" => {
                o.preset = Some(match value("--preset")?.to_ascii_lowercase().as_str() {
                    "draft" | "quick" | "fast" => CompilePresetSetting::Draft,
                    "normal" => CompilePresetSetting::Normal,
                    "final" => CompilePresetSetting::Final,
                    other => return Err(format!("unknown preset {other}")),
                });
            }
            "--copy" => o.copy = Some(true),
            "--no-copy" => o.copy = Some(false),
            "--beside" => o.beside = Some(true),
            "--no-beside" => o.beside = Some(false),
            "--ram-cap" => o.ram_cap = Some(value("--ram-cap")?.parse().map_err(|_| "--ram-cap takes megabytes")?),
            "--summary" => o.summary = Some(PathBuf::from(value("--summary")?)),
            "--settings" => o.settings = Some(PathBuf::from(value("--settings")?)),
            "--local" => o.local = true,
            "--worker" => o.workers.push(value("--worker")?),
            "--password-file" => o.password_file = Some(PathBuf::from(value("--password-file")?)),
            "--no-this-pc" => o.no_this_pc = true,
            "--cloud" => o.cloud = true,
            "--cloud-key-file" => o.cloud_key_file = Some(PathBuf::from(value("--cloud-key-file")?)),
            "--ssh-key-file" => o.ssh_key_file = Some(PathBuf::from(value("--ssh-key-file")?)),
            "--cloud-cap" => {
                o.cloud_cap = Some(value("--cloud-cap")?.parse().ok().filter(|c: &f64| *c > 0.0).ok_or("--cloud-cap takes dollars")?);
            }
            "--cloud-machines" => {
                o.cloud_machines =
                    Some(value("--cloud-machines")?.parse().ok().filter(|n: &u32| (1..=16).contains(n)).ok_or("--cloud-machines takes 1 to 16")?);
            }
            "--cloud-max-dph" => {
                o.cloud_max_dph = Some(value("--cloud-max-dph")?.parse().ok().filter(|c: &f64| *c > 0.0).ok_or("--cloud-max-dph takes dollars")?);
            }
            "--yes" => o.yes = true,
            "--estimate-only" => o.estimate_only = true,
            "--cloud-report" => o.cloud_report = Some(PathBuf::from(value("--cloud-report")?)),
            "-h" | "--help" => return Err(String::new()),
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            map => o.maps.push(PathBuf::from(map)),
        }
    }
    if o.maps.is_empty() {
        return Err("give at least one .vmf".to_owned());
    }
    if o.local && (o.cloud || !o.workers.is_empty() || o.no_this_pc) {
        return Err("--local does not go with --worker, --cloud or --no-this-pc".to_owned());
    }
    Ok(o)
}

fn mount(settings: &Settings) -> (Option<PathBuf>, Option<hp_fs::GameFs>) {
    let g = &settings.game;
    let opts = hp_fs::MountOptions {
        mount_addons: g.mount_addons,
        mount_workshop: g.mount_workshop,
        mount_cfg: g.mount_cfg,
        mount_downloads: g.mount_downloads,
        extra_game_dirs: g.extra_game_dirs.clone(),
        app_ids: g.mount_app_ids.iter().copied().filter(|id| *id > 0).collect(),
        ..hp_fs::MountOptions::default()
    };
    let Some(profile) = g.active_profile() else { return (g.gmod_root.clone(), None) };
    let fs = if g.is_gmod() { hp_fs::GameFs::for_gmod(&profile.root, &opts) } else { hp_fs::GameFs::for_game(&profile, &opts) };
    let fs = fs.map_err(|e| eprintln!("batch: the game files could not be mounted ({e}); custom content is not packed")).ok();
    let root = if g.is_gmod() { profile.root.clone() } else { profile.game_dir.clone() };
    (Some(root).filter(|p| !p.as_os_str().is_empty()), fs)
}

fn apply_worker_options(o: &Options, w: &mut hp_app::settings::WorkerSettings) {
    if o.local {
        w.lan_enabled = false;
        w.cloud.enabled = false;
        w.use_this_pc = true;
        return;
    }
    for a in &o.workers {
        if !w.lan.iter().any(|x| hp_workers::with_default_port(&x.address) == hp_workers::with_default_port(a)) {
            w.lan.push(LanWorker { address: a.clone(), name: String::new(), enabled: true });
        }
        w.lan_enabled = true;
    }
    if let Some(p) = &o.password_file {
        w.password_file = Some(p.clone());
    }
    if o.no_this_pc {
        w.use_this_pc = false;
    }
    let c = &mut w.cloud;
    if o.cloud {
        c.enabled = true;
    }
    if let Some(f) = &o.cloud_key_file {
        c.api_key_file = Some(f.clone());
    }
    if let Some(f) = &o.ssh_key_file {
        c.ssh_key_file = Some(f.clone());
    }
    if let Some(v) = o.cloud_cap {
        c.cap_usd = v;
    }
    if let Some(v) = o.cloud_machines {
        c.max_machines = v;
    }
    if let Some(v) = o.cloud_max_dph {
        c.max_dph = v;
    }
}

fn ask_yes() -> bool {
    eprint!("Rent these machines? [y/N] ");
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).is_ok() && matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

pub fn run(args: &[String]) -> i32 {
    let o = match parse(args) {
        Ok(o) => o,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("{e}");
            }
            eprintln!("{USAGE}");
            return 2;
        }
    };
    crate::app::register_all_translations();
    let mut settings = Settings::load_or_default(&o.settings.clone().unwrap_or_else(Settings::default_path));
    settings.sync_game();
    hp_fs::configure_scan(settings.scan.to_config());
    let mut s = settings.compile.clone();
    s.launch_game = false;
    if let Some(n) = o.jobs {
        s.parallel_jobs = n;
    }
    if let Some(c) = o.copy {
        s.copy_to_maps = c;
    }
    if let Some(b) = o.beside {
        s.bsp_beside_vmf = b;
    }
    if let Some(r) = o.ram_cap {
        s.parallel_ram_cap_mb = r;
    }
    apply_worker_options(&o, &mut s.workers);
    let preset = o.preset.unwrap_or(s.preset);
    let jobs: Vec<BatchJob> = o
        .maps
        .iter()
        .map(|m| BatchJob { vmf: std::path::absolute(m).unwrap_or_else(|_| m.clone()), preset })
        .collect();
    // The cloud: estimate, then a yes (or --yes) before anything is rented.
    let mut confirmed = None;
    if s.workers.cloud.enabled {
        match hp_ui_mapping::workers::cloud_estimate(&s.workers.cloud, &hp_ui_mapping::workers::map_costs(&jobs)) {
            Ok((estimate, offers)) => {
                eprintln!("cloud estimate (one machine per map, cap ${:.2}, {} machine(s) at most):", s.workers.cloud.cap_usd, s.workers.cloud.max_machines);
                for r in &estimate.rows {
                    let o = offers.iter().find(|x| x.id == r.offer);
                    eprintln!(
                        "  {}: offer {} ({} cores, ${:.3}/h, {}) about {:.0} min, ${:.3}",
                        r.map,
                        r.offer,
                        o.map_or(0.0, |o| o.cores),
                        o.map_or(0.0, |o| o.dph),
                        o.map_or("", |o| o.location.as_str()),
                        r.minutes,
                        r.usd
                    );
                }
                if !estimate.over_cap.is_empty() {
                    eprintln!("  on this PC instead: {}", estimate.over_cap.join(", "));
                }
                eprintln!("  total about ${:.2}", estimate.total_usd);
                if o.estimate_only {
                    println!("{}", serde_json::to_string_pretty(&estimate).unwrap_or_default());
                    return 0;
                }
                if estimate.machines > 0 && (o.yes || ask_yes()) {
                    confirmed = Some(hp_ui_mapping::workers::Confirmed { estimate, offers });
                } else {
                    eprintln!("cloud: not used (nothing rented)");
                }
            }
            Err(e) => eprintln!("cloud: {e}; the batch runs without the cloud"),
        }
    } else if o.estimate_only {
        eprintln!("--estimate-only needs the cloud (--cloud)");
        return 2;
    }
    let (root, fs) = mount(&settings);
    let names: Vec<String> =
        jobs.iter().map(|j| j.vmf.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())).collect();
    let (tx, rx) = mpsc::channel::<BatchEvent>();
    let printer = std::thread::spawn(move || {
        let mut last: Vec<String> = vec![String::new(); names.len()];
        for ev in rx {
            if let BatchEvent::Row(i, st) = ev {
                let text = match st {
                    BatchStatus::Running { step, .. } => format!("{step}..."),
                    BatchStatus::Done { ms } => format!("done in {:.1} s", ms as f64 / 1000.0),
                    BatchStatus::Failed(e) => format!("FAILED {}", e.lines().next().unwrap_or("")),
                    BatchStatus::Cancelled => "cancelled".to_owned(),
                    BatchStatus::Waiting => continue,
                };
                if last.get(i).is_some_and(|l| *l != text) {
                    eprintln!("batch: {}: {text}", names[i]);
                    last[i] = text;
                }
            }
        }
    });
    let cancel = AtomicBool::new(false);
    let (report, cloud) = if s.workers.any_remote() {
        let say = |m: String| eprintln!("batch: {m}");
        let r = hp_ui_mapping::workers::run_batch_on_workers(&jobs, &s, root, fs, &cancel, &tx, None, confirmed, &say);
        (r.batch, r.cloud)
    } else {
        (hp_ui_mapping::run_batch(&jobs, &s, root, fs, &cancel, &tx, None), None)
    };
    drop(tx);
    let _ = printer.join();
    println!("{}", report.summary);
    if let Some(f) = &report.summary_file {
        eprintln!("batch: summary saved to {}", f.display());
    }
    if let Some(out) = &o.summary
        && let Err(e) = std::fs::write(out, &report.summary)
    {
        eprintln!("batch: {}: {e}", out.display());
    }
    if let (Some(out), Some(c)) = (&o.cloud_report, &cloud)
        && let Err(e) = std::fs::write(out, serde_json::to_string_pretty(c).unwrap_or_default())
    {
        eprintln!("batch: {}: {e}", out.display());
    }
    if cloud.as_ref().is_some_and(|c| !c.left_running.is_empty()) {
        eprintln!("batch: WARNING: cloud instances still listed: {:?}; destroy them at https://cloud.vast.ai/instances/", cloud.map(|c| c.left_running));
        return 3;
    }
    i32::from(!report.statuses.iter().all(|s| matches!(s, BatchStatus::Done { .. })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_command_line_reads_jobs_preset_and_maps() {
        let o = parse(&args(&["--jobs", "auto", "--preset", "draft", "--no-copy", "a.vmf", "b.vmf"])).expect("ok");
        assert_eq!(o.jobs, Some(0));
        assert_eq!(o.preset, Some(CompilePresetSetting::Draft));
        assert_eq!(o.copy, Some(false));
        assert_eq!(o.maps.len(), 2);
        assert_eq!(parse(&args(&["--jobs", "2", "x.vmf"])).expect("ok").jobs, Some(2));
        assert!(parse(&args(&["--jobs", "0", "x.vmf"])).is_err());
        assert!(parse(&args(&["--jobs", "2"])).is_err(), "no map");
        assert!(parse(&args(&["--bogus", "x.vmf"])).is_err());
    }

    #[test]
    fn worker_options() {
        let o = parse(&args(&["--worker", "10.0.0.2", "--worker", "pc:9000", "--cloud", "--cloud-cap", "1.5", "--yes", "a.vmf"])).unwrap();
        let mut w = hp_app::settings::WorkerSettings::default();
        apply_worker_options(&o, &mut w);
        assert!(w.lan_enabled && w.cloud.enabled && w.use_this_pc);
        assert_eq!(w.lan.len(), 2);
        assert_eq!(w.cloud.cap_usd, 1.5);
        assert_eq!(w.cloud.max_machines, 4, "the setting stays");
        let o = parse(&args(&["--local", "a.vmf"])).unwrap();
        apply_worker_options(&o, &mut w);
        assert!(!w.any_remote());
        assert!(parse(&args(&["--local", "--cloud", "a.vmf"])).is_err());
        assert!(parse(&args(&["--cloud-machines", "40", "a.vmf"])).is_err());
    }
}
