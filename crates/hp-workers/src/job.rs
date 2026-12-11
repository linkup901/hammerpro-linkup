//! What a job is: the compile steps to run (with placeholders for the worker's folders), the files they need and
//! the files to send back.

use std::path::{Path, PathBuf};

use hp_compile::{CompilePlan, StepAction};
use serde::{Deserialize, Serialize};

/// Placeholder for the job's folder on the worker.
pub const JOB_DIR: &str = "{JOB}";
/// Placeholder for the worker's own executable (the built-in compiler).
pub const SELF_EXE: &str = "{SELF}";
/// The only first arguments a job step may have: the built-in compiler's step modes.
pub const ALLOWED_MODES: [&str; 3] = ["--bspc", "--rad", "--cubemaps"];

/// One file of a job, by its path relative to the job folder.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct JobFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct RemoteJob {
    /// Unique per job (letters, digits, `-`, `_`).
    pub id: String,
    /// The map name (for logs).
    pub name: String,
    /// The steps to run; paths use [`JOB_DIR`], the executable is [`SELF_EXE`].
    pub plan: CompilePlan,
    pub files: Vec<JobFile>,
    /// Files to send back when they exist (relative to the job folder).
    pub outputs: Vec<String>,
    /// CSEET: the lighting compiler is "Auto (best for this PC)": the host sends the ray traced lighting step and
    /// each worker decides with its own GPU (no usable GPU: the classic radiosity, see [`auto_lighting_for_worker`]).
    #[serde(default)]
    pub auto_lighting: bool,
}

/// A safe relative path: forward slashes, no root, drive, `..`, empty or odd parts.
pub fn safe_rel(p: &str) -> bool {
    !p.is_empty()
        && p.len() < 512
        && !p.starts_with('/')
        && !p.contains('\\')
        && !p.contains(':')
        && p.split('/').all(|part| !part.is_empty() && part != "." && part != ".." && !part.ends_with(' ') && !part.ends_with('.'))
}

pub fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn swap(s: &str, job_dir: &Path, exe: &Path) -> String {
    let job = job_dir.to_string_lossy();
    s.replace(JOB_DIR, &job).replace(SELF_EXE, &exe.to_string_lossy())
}

impl RemoteJob {
    /// Checks a job a worker received: safe id and paths, and only built-in compiler steps (a worker never runs
    /// another program, whatever the job says).
    pub fn validate(&self) -> Result<(), String> {
        if !safe_id(&self.id) {
            return Err("bad job id".to_owned());
        }
        for f in &self.files {
            if !safe_rel(&f.path) {
                return Err(format!("bad file path {}", f.path));
            }
            if f.sha256.len() != 64 || !f.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("bad hash for {}", f.path));
            }
        }
        for o in &self.outputs {
            if !safe_rel(o) {
                return Err(format!("bad output path {o}"));
            }
        }
        if self.plan.steps.is_empty() {
            return Err("the job has no step".to_owned());
        }
        for s in &self.plan.steps {
            if !matches!(s.action, StepAction::Run) {
                return Err("a job may only run compiler steps".to_owned());
            }
            if s.exe.to_string_lossy() != SELF_EXE {
                return Err("a job may only run the worker's own compiler".to_owned());
            }
            if !s.args.first().is_some_and(|a| ALLOWED_MODES.contains(&a.as_str())) {
                return Err("a job step must be --bspc, --rad or --cubemaps".to_owned());
            }
            if s.workdir.as_ref().is_some_and(|w| !w.to_string_lossy().starts_with(JOB_DIR)) {
                return Err("a job step must work in its job folder".to_owned());
            }
        }
        Ok(())
    }

    /// The plan with the placeholders replaced by this worker's folders.
    pub fn plan_for(&self, job_dir: &Path, exe: &Path) -> CompilePlan {
        let mut plan = self.plan.clone();
        plan.vmf_path = PathBuf::from(swap(&plan.vmf_path.to_string_lossy(), job_dir, exe));
        for s in &mut plan.steps {
            s.exe = PathBuf::from(swap(&s.exe.to_string_lossy(), job_dir, exe));
            for a in &mut s.args {
                *a = swap(a, job_dir, exe);
            }
            if let Some(w) = &s.workdir {
                s.workdir = Some(PathBuf::from(swap(&w.to_string_lossy(), job_dir, exe)));
            }
        }
        plan.cache = None;
        plan.cubemap_args = None;
        plan
    }
}

/// CSEET: the lighting choice of an Auto job on this worker. `gpu`: the worker's GPU usable by wgpu, if any. With
/// one the job's ray traced lighting runs as sent; without, the Ray Tracing flags are taken off the lighting step
/// (classic radiosity, final quality). Returns the line for the job log.
pub fn auto_lighting_for_worker(plan: &mut CompilePlan, gpu: Option<&str>) -> String {
    if let Some(name) = gpu {
        return format!("Lighting Auto on this worker: GPU found: {name}. Choice: Hammer Pro ray traced, final quality. Reason: a GPU usable by wgpu traces the lighting.");
    }
    for s in plan.steps.iter_mut().filter(|s| s.args.first().is_some_and(|a| a == "--rad")) {
        s.args = strip_ray_tracing(&s.args);
    }
    "Lighting Auto on this worker: GPU found: no GPU usable by wgpu. Choice: Hammer Pro classic, final quality. Reason: classic radiosity runs on the processor.".to_owned()
}

/// The lighting arguments without the Ray Tracing flags (`-raytracing [quality]` and the `-rt...` flags with
/// their values).
pub fn strip_ray_tracing(args: &[String]) -> Vec<String> {
    const QUALITIES: [&str; 4] = ["draft", "normal", "final", "optimal"];
    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let low = a.to_ascii_lowercase();
        if low == "-raytracing" {
            i += 1;
            if args.get(i).is_some_and(|v| QUALITIES.contains(&v.to_ascii_lowercase().as_str())) {
                i += 1;
            }
            continue;
        }
        if low.starts_with("-rt") {
            let n = hp_compile::flags::flag_info(hp_compile::StepKind::Rad, a).map_or(0, |f| f.value_count());
            i += 1 + n;
            continue;
        }
        out.push(a.clone());
        i += 1;
    }
    out
}

/// The path of a job file on disk (`rel` uses forward slashes).
pub fn local_path(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, part| p.join(part))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hp_compile::{Step, StepKind};

    fn job() -> RemoteJob {
        let mut plan = CompilePlan::new(format!("{JOB_DIR}/work/m.vmf"));
        plan.steps.push(Step::new(
            StepKind::Bsp,
            SELF_EXE,
            vec!["--bspc".into(), "-game".into(), format!("{JOB_DIR}/game"), format!("{JOB_DIR}/work/m")],
        ));
        RemoteJob {
            id: "j1".into(),
            name: "m".into(),
            plan,
            files: vec![JobFile { path: "work/m.vmf".into(), size: 1, sha256: "a".repeat(64) }],
            outputs: vec!["work/m.bsp".into()],
            auto_lighting: false,
        }
    }

    #[test]
    fn auto_jobs_drop_ray_tracing_on_a_worker_without_gpu() {
        let w = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(
            strip_ray_tracing(&w("--rad -final -raytracing final -rtquality final -rtbounces 4 -rtnoshafts -both m")),
            w("--rad -final -both m")
        );
        let mut plan = CompilePlan::new("m.vmf");
        plan.steps.push(Step::new(StepKind::Rad, SELF_EXE, w("--rad -raytracing -rtdevice auto m")));
        assert!(auto_lighting_for_worker(&mut plan, Some("GPU")).contains("ray traced"));
        assert_eq!(plan.steps[0].args, w("--rad -raytracing -rtdevice auto m"));
        assert!(auto_lighting_for_worker(&mut plan, None).contains("classic"));
        assert_eq!(plan.steps[0].args, w("--rad m"));
    }

    #[test]
    fn safe_paths() {
        for ok in ["work/m.vmf", "game/materials/a b/c.vmt"] {
            assert!(safe_rel(ok), "{ok}");
        }
        for bad in ["", "/etc/passwd", "../x", "a/../b", "C:/x", "a\\b", "a//b", "a/./b", "con."] {
            assert!(!safe_rel(bad), "{bad}");
        }
    }

    #[test]
    fn only_the_builtin_compiler_runs() {
        assert!(job().validate().is_ok());
        let mut j = job();
        j.plan.steps[0].exe = PathBuf::from("C:/Windows/System32/cmd.exe");
        assert!(j.validate().is_err());
        let mut j = job();
        j.plan.steps[0].args[0] = "/c".into();
        assert!(j.validate().is_err());
        let mut j = job();
        j.plan.steps[0].action = StepAction::Copy { from: "a".into(), to: "b".into() };
        assert!(j.validate().is_err());
        let mut j = job();
        j.files[0].path = "../../evil".into();
        assert!(j.validate().is_err());
        let mut j = job();
        j.id = "../x".into();
        assert!(j.validate().is_err());
    }

    #[test]
    fn placeholders_are_replaced() {
        let p = job().plan_for(Path::new("D:/w/jobs/j1"), Path::new("D:/hp/hammerpro.exe"));
        assert_eq!(p.vmf_path, PathBuf::from("D:/w/jobs/j1/work/m.vmf"));
        assert_eq!(p.steps[0].exe, PathBuf::from("D:/hp/hammerpro.exe"));
        assert_eq!(p.steps[0].args[2], "D:/w/jobs/j1/game");
    }
}
