//! Offline render: the render queue runs frame by frame on the cinematic clock (never wall time), waits for
//! assets before each frame, writes a PNG sequence, encodes it with ffmpeg when ffmpeg is found (never
//! downloaded), and writes one manifest per take.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::Receiver;

use hp_app::AppState;
use hp_cine::manifest::{Manifest, sha256_file, sha256_hex};
use hp_cine::queue::{FRAME_PATTERN, Job, JobStatus};

use super::render::{self, CINE_VIEW, R};

/// What reads the cinematic clock during renders, and what does not.
pub(crate) const FOLLOWS_CLOCK: &[&str] = &[
    "animated materials (AnimatedTexture frames) and texture scroll / transform proxies (renderer frame time)",
    "water surfaces (flow and ripples use the renderer frame time)",
    "detail sprite and foliage sway",
    "the sky time uniform",
    "model sequence animation (prop_dynamic idle and sway loops start at 0 and are posed at the frame's time, every model, every frame)",
    "light styles (flickering and pulsing lights in the lighting preview)",
    "camera paths, look targets, FOV and roll keys, handheld noise",
    "environment keys: wind strength, speed and direction (sway), water animation speed, fog density and colour",
    "depth of field focus pulls and autofocus (focus track per frame)",
    "motion blur sub-frames (spread over the shutter angle on the cinematic clock, averaged)",
];
pub(crate) const IGNORES_CLOCK: &[&str] = &[
    "particle system previews: the map's particles are simulated by the particle preview on wall time (its own thread, no seek or reset to a time), so they cannot be stepped on the cinematic clock; left out of takes unless render.particles is on, and then not repeatable",
    "rope simulation (off during capture: ropes render at rest)",
    "auto exposure (captures use a fixed exposure instead)",
    "screen fades and the player view (not used by captures)",
];

/// Renders of one frame at most, looking for two identical ones in a row.
pub(crate) const SETTLE_TRIES: u32 = 8;
/// Before the first frame of a run, its render must stay identical this long.
pub(crate) const WARM_QUIET_SECONDS: f64 = 3.0;

/// Editor time the warm-up of a job run started.
fn since_start(j: &mut Job, now: f64) -> f64 {
    *j.warm_started.get_or_insert(now)
}

static ENCODES: Mutex<Option<HashMap<String, Receiver<Result<PathBuf, String>>>>> = Mutex::new(None);

/// ffmpeg from the project setting, else from PATH. Never downloaded.
pub(crate) fn find_ffmpeg(configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = configured.filter(|p| p.is_file()) {
        return Some(p.to_path_buf());
    }
    let names: &[&str] = if cfg!(windows) { &["ffmpeg.exe"] } else { &["ffmpeg"] };
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

pub(crate) fn project_dir(state: &AppState) -> Option<PathBuf> {
    let rt = &state.runtime.cine;
    rt.path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)).or_else(|| state.doc.path().and_then(|p| p.parent().map(Path::to_path_buf)))
}

/// Queues a take of one or more shots. Returns the job id.
pub(crate) fn submit(state: &mut AppState, shots: &[String], take: &str, size: Option<[u32; 2]>, fps: Option<u32>, encode: bool, out_dir: Option<PathBuf>) -> R<String> {
    let base = project_dir(state).ok_or("save the project (or the map) first: renders go next to it")?;
    let rt = &mut state.runtime.cine;
    let p = rt.project.as_ref().ok_or("no cinematic project is open")?;
    let ids: Vec<String> = if shots.is_empty() { p.ordered().iter().map(|s| s.id.clone()).collect() } else { shots.to_vec() };
    if ids.is_empty() {
        return Err("the project has no shots".into());
    }
    let mut list = Vec::new();
    for id in &ids {
        let s = p.shot(id).ok_or(format!("no shot {id}"))?;
        let problems = s.problems();
        if !problems.is_empty() {
            return Err(problems.join("; "));
        }
        list.push(s);
    }
    let size = size.unwrap_or([p.render.width, p.render.height]);
    let fps = fps.unwrap_or(p.render.fps);
    if ![24, 25, 30, 48, 50, 60].contains(&fps) {
        return Err(format!("{fps} fps: use 24, 30 or 60 (25, 48 and 50 also work)"));
    }
    let root = out_dir.or_else(|| p.render.output_dir.clone()).unwrap_or_else(|| base.join("renders"));
    // Job ids restart each session but takes persist in the project: never reuse a take's id.
    let mut id = rt.queue.new_id();
    while p.take(&id).is_some() || root.join(format!("{}_{id}", hp_cine::queue::safe_name(take))).exists() {
        id = rt.queue.new_id();
    }
    let take = hp_cine::queue::safe_name(take);
    let dir = root.join(format!("{take}_{id}"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    let mut job = Job::new(id.clone(), take, &list, fps, size, dir);
    job.encode = encode;
    rt.queue.push(job);
    rt.status = format!("queued {id}");
    render::begin(state);
    Ok(id)
}

/// One step of the render queue, called once per editor frame (the package tick): polls an encode, or makes
/// one render attempt of the next frame. Rendering one attempt per editor frame lets every other part of
/// the editor (asset loads, texture uploads, the lighting preview) run between attempts, so a frame is only
/// written once two renders on successive editor frames match. Returns true while a job is active.
pub(crate) fn pump(state: &mut AppState) -> bool {
    let Some(job) = state.runtime.cine.queue.current() else {
        render::end(state);
        return false;
    };
    let id = job.id.clone();
    match job.status.clone() {
        JobStatus::Encoding => poll_encode(state, &id),
        JobStatus::Running if job.next_frame >= job.total_frames => finish_frames(state, &id),
        JobStatus::Running => {
            render::begin(state);
            if let Err(e) = render_next(state, &id) {
                if let Some(j) = state.runtime.cine.queue.get_mut(&id) {
                    j.status = JobStatus::Failed(e.clone());
                }
                state.runtime.cine.status = format!("{id} failed: {e}");
            }
        }
        _ => {}
    }
    if !state.runtime.cine.queue.busy() {
        render::end(state);
    }
    state.runtime.cine.queue.busy()
}

fn render_next(state: &mut AppState, id: &str) -> R<()> {
    let (wait_max, max_tries) = state
        .runtime
        .cine
        .project
        .as_ref()
        .map_or((30.0, SETTLE_TRIES), |p| (p.render.asset_wait_seconds.clamp(0.0, 600.0), p.render.settle_tries.clamp(1, 32)));
    // Wait for assets across editor frames (never longer than asset_wait_seconds per frame).
    let now = state.frame.time;
    let since = *state.runtime.cine.wait_since.get_or_insert(now);
    let take_time = {
        let j = state.runtime.cine.queue.get(id).ok_or("the job is gone")?;
        hp_cine::CinematicClock { fps: j.fps, frame: j.next_frame }.time()
    };
    let ready = render::sync_ready(state, Some(take_time));
    if !ready && now - since < wait_max {
        return Ok(());
    }
    let waited = now > since;
    state.runtime.cine.wait_since = None;
    let rt = &state.runtime.cine;
    let job = rt.queue.get(id).ok_or("the job is gone")?;
    let frame = job.next_frame;
    let (shot_id, t) = job.locate(frame).ok_or("frame outside the take")?;
    let shot = rt.project.as_ref().and_then(|p| p.shot(shot_id)).cloned().ok_or(format!("shot {shot_id} was deleted"))?;
    let path = job.frame_path(frame);
    let size = [job.width, job.height];
    // The clock of the whole take (frame / fps) drives animation, so it runs on across shots.
    let clock = hp_cine::CinematicClock { fps: job.fps, frame };
    // Environment keys, depth of field and motion blur (sub-frames on the cinematic clock).
    let img = super::effects::render_shot_frame(state, CINE_VIEW, &shot, t, clock.time(), clock.fps, size, true)?;
    let pixels = sha256_hex(img.as_raw());
    let j = state.runtime.cine.queue.get_mut(id).ok_or("the job is gone")?;
    if waited {
        j.frames_waited_for_assets += 1;
    }
    let same = j.settle.as_ref().is_some_and(|(f, h)| *f == frame && *h == pixels);
    if !same {
        j.settle_since = now;
    }
    if !j.warmed && max_tries > 1 {
        // Warm-up: the first frame of a run is rendered every editor frame until it stayed identical for a
        // quiet spell (the editor finishes uploads and texture restores in steps further apart than a frame).
        let quiet = now - j.settle_since;
        if !(same && quiet >= WARM_QUIET_SECONDS) && now - since_start(j, now) < wait_max.max(WARM_QUIET_SECONDS * 2.0) {
            j.settle = Some((frame, pixels));
            return Ok(());
        }
        if !(same && quiet >= WARM_QUIET_SECONDS) {
            j.warnings.push(format!("frame {frame}: the scene did not stay still for {WARM_QUIET_SECONDS} s before the take"));
        }
        j.warmed = true;
        j.warm_started = None;
    } else {
        j.settle_tries = if j.settle.as_ref().is_some_and(|(f, _)| *f == frame) { j.settle_tries + 1 } else { 1 };
        if max_tries > 1 && !same && j.settle_tries < max_tries {
            // Render it again next editor frame.
            j.settle = Some((frame, pixels));
            return Ok(());
        }
        if max_tries > 1 && !same {
            j.frames_unsettled += 1;
        }
    }
    if !ready {
        j.frames_rendered_while_loading += 1;
    }
    j.settle = None;
    j.settle_tries = 0;
    let png = render::png_bytes(&img)?;
    std::fs::write(&path, &png).map_err(|e| format!("writing {}: {e}", path.display()))?;
    let j = state.runtime.cine.queue.get_mut(id).ok_or("the job is gone")?;
    j.frame_sha256.truncate(frame as usize);
    j.frame_sha256.push(sha256_hex(&png));
    j.next_frame = frame + 1;
    Ok(())
}

fn finish_frames(state: &mut AppState, id: &str) {
    let project_ffmpeg = state.runtime.cine.project.as_ref().and_then(|p| p.render.ffmpeg.clone());
    let crf = state.runtime.cine.project.as_ref().map_or(18, |p| p.render.crf).min(51);
    let Some(job) = state.runtime.cine.queue.get_mut(id) else { return };
    if !job.encode {
        job.status = JobStatus::Done;
        write_manifest(state, id);
        return;
    }
    let Some(ffmpeg) = find_ffmpeg(project_ffmpeg.as_deref()) else {
        job.warnings.push("ffmpeg was not found (set render.ffmpeg or add it to PATH): the take is a PNG sequence only".into());
        job.status = JobStatus::Done;
        write_manifest(state, id);
        return;
    };
    job.status = JobStatus::Encoding;
    let out = job.out_dir.join(format!("{}.mp4", job.take));
    let args: Vec<String> = vec![
        "-y".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-framerate".into(),
        job.fps.to_string(),
        "-i".into(),
        job.out_dir.join(FRAME_PATTERN).display().to_string(),
        "-c:v".into(),
        "libx264".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-crf".into(),
        crf.to_string(),
        "-movflags".into(),
        "+faststart".into(),
        out.display().to_string(),
    ];
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut cmd = std::process::Command::new(&ffmpeg);
        cmd.args(&args).stdin(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let r = match cmd.output() {
            Ok(o) if o.status.success() && out.is_file() => Ok(out),
            Ok(o) => Err(format!("ffmpeg failed: {}", String::from_utf8_lossy(&o.stderr).trim())),
            Err(e) => Err(format!("running ffmpeg: {e}")),
        };
        let _ = tx.send(r);
    });
    ENCODES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(id.to_owned(), rx);
}

fn poll_encode(state: &mut AppState, id: &str) {
    let result = {
        let mut g = ENCODES.lock().unwrap_or_else(|e| e.into_inner());
        let map = g.get_or_insert_with(HashMap::new);
        match map.get(id).map(Receiver::try_recv) {
            Some(Ok(r)) => {
                map.remove(id);
                Some(r)
            }
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) => None,
            Some(Err(_)) | None => Some(Err("the encoder stopped".into())),
        }
    };
    let Some(result) = result else { return };
    let delete = state.runtime.cine.project.as_ref().is_some_and(|p| p.render.delete_frames_after_encode);
    let Some(job) = state.runtime.cine.queue.get_mut(id) else { return };
    match result {
        Ok(mp4) => {
            job.outputs.push(mp4.display().to_string());
            if delete {
                for f in 0..job.total_frames {
                    let _ = std::fs::remove_file(job.frame_path(f));
                }
                job.warnings.push("frames deleted after encoding (frame hashes kept in the manifest)".into());
            }
        }
        Err(e) => job.warnings.push(e),
    }
    job.status = JobStatus::Done;
    write_manifest(state, id);
}

/// Builds the manifest of a job.
pub(crate) fn manifest(state: &AppState, id: &str) -> Option<Manifest> {
    let rt = &state.runtime.cine;
    let job = rt.queue.get(id)?;
    let project = rt.project.as_ref();
    let map = state.doc.path().map(Path::to_path_buf);
    let shots = job.segments.iter().filter_map(|s| project.and_then(|p| p.shot(&s.shot)).cloned()).collect::<Vec<_>>();
    let lens_ratio = shots.first().map_or(16.0 / 9.0, |s| s.lens.ratio());
    let mut outputs = job.outputs.clone();
    if (0..job.total_frames).all(|f| job.frame_path(f).is_file()) && job.total_frames > 0 {
        outputs.insert(0, job.out_dir.join(FRAME_PATTERN).display().to_string());
    }
    let mut warnings = job.warnings.clone();
    if state.doc.is_dirty() {
        warnings.push("the map had unsaved changes: map_sha256 is the file on disk".into());
    }
    Some(Manifest {
        format: hp_cine::FORMAT_VERSION,
        job_id: job.id.clone(),
        take: job.take.clone(),
        cseet_version: format!("CSEET {}", env!("CARGO_PKG_VERSION")),
        map_path: map.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
        map_sha256: map.as_deref().and_then(|p| sha256_file(p).ok()).unwrap_or_default(),
        project_path: rt.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
        created_unix: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()),
        settings: project.map(|p| p.render.clone()).unwrap_or_default(),
        resolution: [job.width, job.height],
        active_area: hp_cine::path::active_area(job.width, job.height, lens_ratio),
        fps: job.fps,
        frames: job.next_frame,
        frame_pattern: FRAME_PATTERN.into(),
        shots,
        frame_sha256: job.frame_sha256.clone(),
        outputs,
        frames_waited_for_assets: job.frames_waited_for_assets,
        frames_rendered_while_loading: job.frames_rendered_while_loading,
        frames_unsettled: job.frames_unsettled,
        follows_clock: FOLLOWS_CLOCK.iter().map(|s| (*s).to_owned()).collect(),
        ignores_clock: IGNORES_CLOCK.iter().map(|s| (*s).to_owned()).collect(),
        warnings,
    })
}

pub(crate) fn write_manifest(state: &mut AppState, id: &str) -> Option<PathBuf> {
    let m = manifest(state, id)?;
    let job = state.runtime.cine.queue.get(id)?;
    let path = job.out_dir.join("manifest.json");
    match m.save(&path) {
        Ok(()) => {
            let p = path.display().to_string();
            if let Some(j) = state.runtime.cine.queue.get_mut(id)
                && !j.outputs.contains(&p)
            {
                j.outputs.push(p);
            }
            state.runtime.cine.status = format!("{id} done");
            record_take(state, id, &m, &path);
            Some(path)
        }
        Err(e) => {
            if let Some(j) = state.runtime.cine.queue.get_mut(id) {
                j.warnings.push(e);
            }
            None
        }
    }
}

/// Every render is a take: records the job in the project (a shot without a selected take selects it).
fn record_take(state: &mut AppState, id: &str, m: &Manifest, manifest_path: &Path) {
    let Some(job) = state.runtime.cine.queue.get(id) else { return };
    let shot = if job.segments.len() == 1 { job.segments[0].shot.clone() } else { "sequence".to_owned() };
    let video = job.outputs.iter().map(PathBuf::from).find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")));
    let take = hp_cine::production::Take {
        id: job.id.clone(),
        shot,
        dir: job.out_dir.clone(),
        video,
        manifest: Some(manifest_path.to_path_buf()),
        frames: job.next_frame,
        fps: job.fps,
        resolution: [job.width, job.height],
        created_unix: m.created_unix,
        digest: m.take_digest(),
        status: job.status.id().to_owned(),
        ..Default::default()
    };
    let rt = &mut state.runtime.cine;
    if let Some(p) = rt.project.as_mut() {
        p.add_take(take);
        rt.dirty = true;
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffmpeg_lookup_prefers_the_configured_file() {
        let dir = std::env::temp_dir().join(format!("cine-ff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("my-ffmpeg.exe");
        std::fs::write(&f, b"x").unwrap();
        assert_eq!(find_ffmpeg(Some(&f)), Some(f.clone()));
        let missing = dir.join("nope.exe");
        assert_ne!(find_ffmpeg(Some(&missing)), Some(missing));
        let _ = std::fs::remove_dir_all(dir);
        assert!(!FOLLOWS_CLOCK.is_empty() && !IGNORES_CLOCK.is_empty());
    }

    #[test]
    fn job_ids_never_reuse_a_take_id() {
        let dir = std::env::temp_dir().join(format!("cine-jobid-{}", std::process::id()));
        let mut s = hp_app::testing::test_state();
        let mut p = hp_cine::CineProject::default();
        let mut sh = hp_cine::Shot::new("a", "a");
        sh.keyframes = vec![hp_cine::Keyframe::default(), hp_cine::Keyframe { time: 1.0, ..Default::default() }];
        p.shots.push(sh);
        p.add_take(hp_cine::production::Take { id: "job1".into(), shot: "a".into(), status: "done".into(), ..Default::default() });
        s.runtime.cine.project = Some(p);
        s.runtime.cine.path = Some(dir.join("p.cine.json"));
        let id = submit(&mut s, &["a".into()], "t", Some([32, 18]), Some(24), false, None).unwrap();
        assert_ne!(id, "job1");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_take_without_a_saved_project_or_map_is_refused() {
        let mut s = hp_app::testing::test_state();
        s.runtime.cine.project = Some(hp_cine::CineProject::default());
        assert!(submit(&mut s, &[], "t", None, None, false, None).is_err());
    }
}
