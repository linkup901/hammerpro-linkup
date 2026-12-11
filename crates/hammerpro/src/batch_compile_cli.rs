//! CSEET: `hammerpro --batch-compile` compiles several maps without opening the editor, with the same pipeline,
//! settings and parallel scheduler as File > Run > Batch compile, on this PC and the configured compile workers.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

use hp_app::settings::{CompilePresetSetting, LanWorker, Settings};
use hp_ui_mapping::{BatchEvent, BatchJob, BatchStatus};

pub const ARG: &str = "--batch-compile";

const USAGE: &str = "usage: hammerpro --batch-compile [--jobs N|auto] [--preset draft|normal|final] [--copy|--no-copy] \
[--beside|--no-beside] [--ram-cap MB] [--summary FILE] [--settings FILE] [--compiler auto|builtin|ID] \
[--auto-order LIST] [workers] map.vmf...\n\
  --jobs      maps compiled at the same time on this PC (default: the Parallel jobs setting; auto picks from cores and memory)\n\
  --preset    preset of every map: draft, normal, final or a named compile preset (default: the compile window's)\n\
  --named     named compile preset of every map (default: each map's assigned preset, if any)\n\
  --compiler  compiler of every map: auto (best for this PC, picked from each PC's GPU; the log says why),\n\
              builtin, or a compiler profile id or name (default: the compile window's)\n\
  --auto-order ranking of Auto, e.g. profile,ray_traced,classic (default: the setting)\n\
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
The game is never launched. Exit code 0 when every map compiled.";

#[derive(Debug, Default, PartialEq)]
struct Options {
    maps: Vec<PathBuf>,
    jobs: Option<u32>,
    preset: Option<CompilePresetSetting>,
    named: Option<String>,
    copy: Option<bool>,
    beside: Option<bool>,
    ram_cap: Option<u32>,
    summary: Option<PathBuf>,
    settings: Option<PathBuf>,
    compiler: Option<String>,
    auto_order: Option<Vec<hp_app::settings::lighting_auto::AutoOption>>,
    local: bool,
    workers: Vec<String>,
    password_file: Option<PathBuf>,
    no_this_pc: bool,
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
                let v = value("--preset")?;
                match v.to_ascii_lowercase().as_str() {
                    "draft" | "quick" | "fast" => o.preset = Some(CompilePresetSetting::Draft),
                    "normal" => o.preset = Some(CompilePresetSetting::Normal),
                    "final" => o.preset = Some(CompilePresetSetting::Final),
                    _ if v.trim().is_empty() => return Err("--preset needs a name".to_owned()),
                    _ => o.named = Some(v.trim().to_owned()),
                }
            }
            "--named" => o.named = Some(value("--named")?.trim().to_owned()).filter(|n| !n.is_empty()),
            "--copy" => o.copy = Some(true),
            "--no-copy" => o.copy = Some(false),
            "--beside" => o.beside = Some(true),
            "--no-beside" => o.beside = Some(false),
            "--ram-cap" => o.ram_cap = Some(value("--ram-cap")?.parse().map_err(|_| "--ram-cap takes megabytes")?),
            "--summary" => o.summary = Some(PathBuf::from(value("--summary")?)),
            "--settings" => o.settings = Some(PathBuf::from(value("--settings")?)),
            "--compiler" => o.compiler = Some(value("--compiler")?.trim().to_owned()).filter(|c| !c.is_empty()),
            "--auto-order" => o.auto_order = Some(hp_app::settings::lighting_auto::parse_order(&value("--auto-order")?)?),
            "--local" => o.local = true,
            "--worker" => o.workers.push(value("--worker")?),
            "--password-file" => o.password_file = Some(PathBuf::from(value("--password-file")?)),
            "--no-this-pc" => o.no_this_pc = true,
            "-h" | "--help" => return Err(String::new()),
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            map => o.maps.push(PathBuf::from(map)),
        }
    }
    if o.maps.is_empty() {
        return Err("give at least one .vmf".to_owned());
    }
    if o.local && (!o.workers.is_empty() || o.no_this_pc) {
        return Err("--local does not go with --worker or --no-this-pc".to_owned());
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
    if let Some(order) = &o.auto_order {
        s.lighting_auto_order.clone_from(order);
    }
    if let Some(c) = &o.compiler {
        if hp_app::settings::lighting_auto::is_auto_id(c) || hp_app::settings::compilers::is_builtin_id(c) {
            s.set_active_compiler(if hp_app::settings::compilers::is_builtin_id(c) { "builtin" } else { "auto" });
        } else {
            let all = hp_app::settings::compilers::all_compilers(&s.compilers, &[]);
            match hp_app::settings::compilers::find_compiler(&all, c) {
                Some(p) => s.set_active_compiler(&p.id.clone()),
                None => {
                    eprintln!("batch: no compiler called {c}");
                    return 2;
                }
            }
        }
    }
    if s.uses_auto_compiler() {
        let gpu = hp_ui_mapping::compile_auto_light::detect_gpu();
        eprintln!("batch: lighting compiler Auto (best for this PC), GPU found: {}", gpu.describe());
    }
    if let Some(n) = &o.named
        && hp_app::settings::compile_presets::find_preset(&hp_app::settings::compile_presets::all_presets(&s.named_presets), n)
            .is_none()
    {
        eprintln!("batch: no compile preset called {n}");
        return 2;
    }
    let preset = o.preset.unwrap_or(s.preset);
    let jobs: Vec<BatchJob> = o
        .maps
        .iter()
        .map(|m| {
            let vmf = std::path::absolute(m).unwrap_or_else(|_| m.clone());
            hp_ui_mapping::compile_presets::batch_job(vmf, preset, o.named.as_deref())
        })
        .collect();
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
    let report = if s.workers.any_remote() {
        let say = |m: String| eprintln!("batch: {m}");
        hp_ui_mapping::workers::run_batch_on_workers(&jobs, &s, root, fs, &cancel, &tx, None, &say)
    } else {
        hp_ui_mapping::run_batch(&jobs, &s, root, fs, &cancel, &tx, None)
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
        let a = parse(&args(&["--compiler", "auto", "--auto-order", "ray_traced", "x.vmf"])).expect("auto");
        assert_eq!(a.compiler.as_deref(), Some("auto"));
        assert_eq!(a.auto_order.as_ref().map(|o| o[0]), Some(hp_app::settings::lighting_auto::AutoOption::RayTraced));
        assert!(parse(&args(&["--auto-order", "vrad", "x.vmf"])).is_err());
        let o = parse(&args(&["--preset", "VRAD++", "x.vmf"])).expect("named");
        assert_eq!((o.preset, o.named.as_deref()), (None, Some("VRAD++")));
        let o = parse(&args(&["--named", "Stock vbsp/vvis/vrad", "--preset", "final", "x.vmf"])).expect("both");
        assert_eq!((o.preset, o.named.as_deref()), (Some(CompilePresetSetting::Final), Some("Stock vbsp/vvis/vrad")));
    }

    #[test]
    fn worker_options() {
        let o = parse(&args(&["--worker", "10.0.0.2", "--worker", "pc:9000", "a.vmf"])).unwrap();
        let mut w = hp_app::settings::WorkerSettings::default();
        apply_worker_options(&o, &mut w);
        assert!(w.lan_enabled && w.use_this_pc);
        assert_eq!(w.lan.len(), 2);
        let o = parse(&args(&["--local", "a.vmf"])).unwrap();
        apply_worker_options(&o, &mut w);
        assert!(!w.any_remote());
        assert!(parse(&args(&["--local", "--worker", "pc", "a.vmf"])).is_err());
        assert!(parse(&args(&["--cloud", "a.vmf"])).is_err(), "no cloud in CSEET");
    }
}
