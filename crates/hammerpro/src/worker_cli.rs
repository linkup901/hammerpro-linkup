//! CSEET: `hammerpro --worker` runs this PC as a compile worker for batch compiles of other PCs (see hp-workers).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use hp_app::settings::Settings;

pub const ARG: &str = "--worker";

const USAGE: &str = "usage: hammerpro --worker [--lan | --bind ADDR:PORT] [--port N] [--password-file FILE] [--name NAME] \
[--slots N] [--cache DIR] [--settings FILE]\n\
  (default)        listen on 127.0.0.1 only (this PC)\n\
  --lan            listen on every network interface and answer discovery from other PCs\n\
  --bind           listen on this address only\n\
  --port           the port (default 27960)\n\
  --password-file  the shared password (default: worker_password.txt in Hammer Pro's settings folder, made when missing)\n\
  --slots          maps compiled at the same time (default: the Parallel jobs setting)\n\
  --cache          job folders and the file cache (default: Hammer Pro's cache folder, worker)\n\
The worker only runs Hammer Pro's own compiler on the jobs it receives. Stop it with Ctrl+C.";

#[derive(Debug, Default, PartialEq)]
struct Options {
    lan: bool,
    bind: Option<String>,
    port: Option<u16>,
    password_file: Option<PathBuf>,
    name: Option<String>,
    slots: Option<u32>,
    cache: Option<PathBuf>,
    settings: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match a.as_str() {
            "--lan" => o.lan = true,
            "--bind" => o.bind = Some(value("--bind")?),
            "--port" => o.port = Some(value("--port")?.parse().map_err(|_| "--port takes a number")?),
            "--password-file" => o.password_file = Some(PathBuf::from(value("--password-file")?)),
            "--name" => o.name = Some(value("--name")?),
            "--slots" => {
                o.slots = Some(value("--slots")?.parse::<u32>().ok().filter(|n| (1..=16).contains(n)).ok_or("--slots takes 1 to 16")?);
            }
            "--cache" => o.cache = Some(PathBuf::from(value("--cache")?)),
            "--settings" => o.settings = Some(PathBuf::from(value("--settings")?)),
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown option {other}")),
        }
    }
    if o.lan && o.bind.is_some() {
        return Err("--lan and --bind do not go together".into());
    }
    Ok(o)
}

/// Where to listen: loopback unless the user asked for the network (the CSEET net rule: localhost or explicit).
fn bind_addr(o: &Options) -> Result<SocketAddr, String> {
    let port = o.port.unwrap_or(hp_workers::DEFAULT_PORT);
    match (&o.bind, o.lan) {
        (Some(b), _) => {
            let full = if b.contains(':') && !b.starts_with('[') && b.matches(':').count() == 1 || b.contains("]:") {
                b.clone()
            } else {
                format!("{b}:{port}")
            };
            full.parse().map_err(|_| format!("--bind: {b} is not an address"))
        }
        (None, true) => Ok(SocketAddr::from(([0, 0, 0, 0], port))),
        (None, false) => Ok(SocketAddr::from(([127, 0, 0, 1], port))),
    }
}

struct StderrLog;

impl log::Log for StderrLog {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= log::Level::Info && (m.target().starts_with("hp_workers") || m.target().starts_with("hammerpro"))
    }
    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            eprintln!("{} {}", chrono::Local::now().format("%H:%M:%S"), r.args());
        }
    }
    fn flush(&self) {}
}

static LOGGER: StderrLog = StderrLog;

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
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(log::LevelFilter::Info));
    let settings = Settings::load_or_default(&o.settings.clone().unwrap_or_else(Settings::default_path));
    let bind = match bind_addr(&o) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let pw_file = o.password_file.clone().unwrap_or_else(|| settings.compile.workers.password_path());
    let password = match hp_workers::auth::ensure_password_file(&pw_file) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("worker: {e}");
            return 2;
        }
    };
    let slots = o.slots.unwrap_or_else(|| u32::try_from(hp_compile::parallel::resolve_jobs(settings.compile.parallel_jobs)).unwrap_or(1));
    let cfg = hp_workers::server::ServerConfig {
        bind,
        password,
        name: o.name.clone().unwrap_or_else(hp_workers::host_name),
        slots,
        cache_dir: o.cache.clone().unwrap_or_else(|| Settings::cache_dir().join("worker")),
        discoverable: o.lan || o.bind.is_some(),
        exe: match std::env::current_exe() {
            Ok(e) => e,
            Err(e) => {
                eprintln!("worker: {e}");
                return 1;
            }
        },
        gpu: hp_ui_mapping::compile_auto_light::detect_gpu().vendor.map(|_| hp_ui_mapping::compile_auto_light::detect_gpu().describe()),
    };
    eprintln!("worker: password file {}", pw_file.display());
    let stop = Arc::new(AtomicBool::new(false));
    match hp_workers::server::serve(cfg, stop, |addr| eprintln!("worker: ready on {addr}")) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("worker: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_worker_listens_on_loopback_unless_told() {
        let o = parse(&args(&[])).unwrap();
        assert_eq!(bind_addr(&o).unwrap(), "127.0.0.1:27960".parse().unwrap());
        let o = parse(&args(&["--lan", "--port", "9000"])).unwrap();
        assert_eq!(bind_addr(&o).unwrap(), "0.0.0.0:9000".parse().unwrap());
        let o = parse(&args(&["--bind", "192.168.1.5", "--port", "9001"])).unwrap();
        assert_eq!(bind_addr(&o).unwrap(), "192.168.1.5:9001".parse().unwrap());
        let o = parse(&args(&["--bind", "192.168.1.5:9100"])).unwrap();
        assert_eq!(bind_addr(&o).unwrap(), "192.168.1.5:9100".parse().unwrap());
        assert!(parse(&args(&["--lan", "--bind", "1.2.3.4"])).is_err());
        assert!(parse(&args(&["--slots", "0"])).is_err());
        assert!(parse(&args(&["--bogus"])).is_err());
    }
}
