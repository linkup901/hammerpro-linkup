//! Cinematic stage 5 in the editor: "Export to game" (files the real game can play and record: runtime cfg,
//! map instance, camera file, export.json and a RUN-PLAN.md) and importing the recorded movie frames back as
//! takes. Nothing here starts the game. The maths is in `hp_cine::ingame`.

use std::path::{Path, PathBuf};

use hp_app::AppState;
use hp_cine::ingame::{self, ExportInfo, ExportOptions, Method};
use hp_cine::manifest::{Manifest, sha256_file};
use hp_cine::production::{Take, unix_now};
use serde_json::{Value, json};

use super::jobs;
use super::render::R;

/// The game's mod folder, if the editor has one.
pub(crate) fn game_dir(state: &AppState) -> Option<PathBuf> {
    state.assets.fs().and_then(|f| f.game_dir()).map(Path::to_path_buf)
}

/// True when `out` is inside the live mod folder (exports never go there).
pub(crate) fn inside(out: &Path, dir: &Path) -> bool {
    let norm = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().replace('/', "\\").trim_start_matches(r"\\?\").to_ascii_lowercase();
    let (o, d) = (norm(out), norm(dir));
    o == d || o.starts_with(&format!("{}\\", d.trim_end_matches('\\')))
}

fn write(dir: &Path, rel: &str, text: &str) -> R<PathBuf> {
    let p = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("creating {}: {e}", parent.display()))?;
    }
    std::fs::write(&p, text).map_err(|e| format!("writing {}: {e}", p.display()))?;
    Ok(p)
}

/// Exports shots (empty: the sequence) for the game. Returns a summary.
pub(crate) fn export(state: &AppState, ids: &[String], mut o: ExportOptions, out: Option<PathBuf>) -> R<Value> {
    let p = state.runtime.cine.project.as_ref().ok_or("no cinematic project is open")?;
    if !ingame::valid_name(&o.name) {
        return Err("name: letters, digits and _ only (at most 48)".into());
    }
    let out = match out {
        Some(o) => o,
        None => jobs::project_dir(state).ok_or("save the project (or the map) first, or give an output folder")?.join("ingame"),
    };
    if let Some(g) = game_dir(state)
        && inside(&out, &g)
    {
        return Err(format!("{} is inside the game's mod folder {}: export somewhere else (the run plan copies the cfgs in)", out.display(), g.display()));
    }
    if o.map.is_empty() {
        o.map = p
            .map
            .as_deref()
            .or(state.doc.path())
            .and_then(|m| m.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
    }
    let (samples, ranges) = ingame::sample_sequence(p, ids, &o)?;
    let mut info = ingame::export_info(p, &samples, &ranges, &o);
    std::fs::create_dir_all(&out).map_err(|e| format!("creating {}: {e}", out.display()))?;
    let mut files = Vec::new();
    if o.methods.contains(&Method::Runtime) {
        for f in ingame::runtime_cfgs(&samples, &o) {
            files.push(write(&out, &f.rel, &f.text)?);
        }
    }
    if o.methods.contains(&Method::Instance) {
        let (vmf, rep) = ingame::instance_vmf(&samples, &o);
        if rep.entity_bytes > 120_000 {
            info.warnings.push(format!(
                "the instance adds ~{} KB of entity data (the BSP entity lump holds 384 KB in all): raise instance_stride",
                rep.entity_bytes / 1024
            ));
        }
        files.push(write(&out, &format!("{}_camera.vmf", o.name), &vmf)?);
        info.instance = Some(rep);
        files.push(write(&out, &format!("cfg/cine/{}_instance.cfg", o.name), &ingame::instance_cfg(&info))?);
    }
    if o.methods.contains(&Method::CameraFile) {
        files.push(write(&out, &format!("{}_camera.csv", o.name), &ingame::camera_csv(&samples, o.fps))?);
    }
    if o.methods.contains(&Method::ClientHook) {
        files.push(write(&out, &format!("cfg/cine/{}_camera.csv", o.name), &ingame::camera_csv(&samples, o.fps))?);
        files.push(write(&out, &format!("cfg/cine/{}_hook.cfg", o.name), &ingame::hook_cfg(&info))?);
    }
    let game = game_dir(state).map(|g| g.display().to_string()).unwrap_or_else(|| "<mod folder>".into());
    let exe = state
        .settings
        .compile
        .game_exe_path
        .as_ref()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<game exe>".into());
    let plan = ingame::run_plan(&info, &out.display().to_string(), &game, &exe);
    files.push(write(&out, &format!("{}_RUN-PLAN.md", o.name), &plan)?);
    files.push(write(&out, "RUN-PLAN.md", &plan)?);
    info.files = files.iter().map(|f| f.strip_prefix(&out).unwrap_or(f).display().to_string()).collect();
    info.files.push(format!("{}_export.json", o.name));
    info.files.push("export.json".into());
    let json_text = serde_json::to_string_pretty(&info).unwrap_or_default();
    write(&out, &format!("{}_export.json", o.name), &json_text)?;
    let info_path = write(&out, "export.json", &json_text)?;
    Ok(json!({
        "folder": out.display().to_string(),
        "export": info_path.display().to_string(),
        "run_plan": out.join("RUN-PLAN.md").display().to_string(),
        "frames": info.frames,
        "shots": info.ranges.iter().map(|r| json!({ "shot": r.shot, "first": r.first, "frames": r.frames })).collect::<Vec<_>>(),
        "methods": o.methods.iter().map(|m| m.id()).collect::<Vec<_>>(),
        "files": info.files,
        "instance": info.instance,
        "fov_quantization_deg": info.fov_quantization_deg,
        "warnings": info.warnings,
        "note": "nothing was run: RUN-PLAN.md lists the game steps",
    }))
}

fn luma_small(path: &Path) -> R<Vec<f32>> {
    let img = image::open(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let small = img.resize_exact(64, 36, image::imageops::FilterType::Triangle).to_luma8();
    Ok(small.pixels().map(|p| f32::from(p.0[0])).collect())
}

/// Mean absolute difference between consecutive recorded frames (downscaled), used to find the cuts.
fn frame_diffs(frames: &[PathBuf], upto: usize) -> R<Vec<f64>> {
    let mut out = Vec::new();
    let mut prev = None;
    for f in frames.iter().take(upto) {
        let cur = luma_small(f)?;
        if let Some(p) = &prev {
            let p: &Vec<f32> = p;
            out.push(p.iter().zip(&cur).map(|(a, b)| f64::from((a - b).abs())).sum::<f64>() / cur.len().max(1) as f64);
        }
        prev = Some(cur);
    }
    Ok(out)
}

/// Imports a recording made from an export: picks each output frame from the movie, writes one take per
/// shot (PNG frames, manifest, video when ffmpeg is there) and adds them to the project.
pub(crate) fn import(state: &mut AppState, export: &Path, recorded: Option<PathBuf>, offset: Option<i64>, encode: bool) -> R<Value> {
    let text = std::fs::read_to_string(export).map_err(|e| format!("reading {}: {e}", export.display()))?;
    let info: ExportInfo = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", export.display()))?;
    let base = export.parent().unwrap_or(Path::new("."));
    let rec_dir = recorded.unwrap_or_else(|| base.join("recorded"));
    let frames = ingame::list_movie_frames(&rec_dir, &info.movie_prefix);
    if frames.is_empty() {
        return Err(format!("no {}####.tga frames in {}", info.movie_prefix, rec_dir.display()));
    }
    let mut warnings = Vec::new();
    let off = match offset {
        Some(o) => o,
        None => {
            let upto = (info.recorded_index.last().copied().unwrap_or(0) as usize + 8).min(frames.len());
            let diffs = frame_diffs(&frames, upto)?;
            match ingame::estimate_offset(&diffs, &info, 40) {
                Some(o) => o,
                None => {
                    warnings.push("no cut found to align the recording: offset 0 used (check frame 0)".to_owned());
                    0
                }
            }
        }
    };
    let sel = ingame::select_frames(&info, frames.len(), off)?;
    let need = info.recorded_index.last().copied().unwrap_or(0) as i64 + off;
    if need >= frames.len() as i64 {
        warnings.push(format!("the recording ends {} frame(s) early: the last shot holds its last recorded frame", need + 1 - frames.len() as i64));
    }
    let proj_dir = jobs::project_dir(state).unwrap_or_else(|| base.to_path_buf());
    let ffmpeg = {
        let p = state.runtime.cine.project.as_ref().ok_or("no cinematic project is open")?;
        jobs::find_ffmpeg(p.render.ffmpeg.as_deref())
    };
    let stamp = unix_now();
    let mut takes = Vec::new();
    for (range, idx) in sel {
        let id = format!("ingame_{}_{}_{}", info.name, range.shot, stamp);
        let dir = proj_dir.join("renders").join(&id);
        std::fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
        let mut hashes = Vec::new();
        let mut size = [0u32; 2];
        for (k, &i) in idx.iter().enumerate() {
            let img = image::open(&frames[i]).map_err(|e| format!("reading {}: {e}", frames[i].display()))?.to_rgba8();
            let img = crop_to_area(img, range.active_area, info.resolution);
            size = [img.width(), img.height()];
            let dst = dir.join(format!("frame_{k:05}.png"));
            img.save(&dst).map_err(|e| format!("writing {}: {e}", dst.display()))?;
            hashes.push(sha256_file(&dst)?);
        }
        let mut video = None;
        if encode && let Some(ff) = &ffmpeg {
            let out = dir.join(format!("{id}.mp4"));
            let mut cmd = std::process::Command::new(ff);
            cmd.args(["-y", "-v", "error", "-framerate", &info.fps.to_string(), "-i"])
                .arg(dir.join("frame_%05d.png"))
                .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18"])
                .arg(&out)
                .stdin(std::process::Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            match cmd.output() {
                Ok(o) if o.status.success() && out.is_file() => video = Some(out),
                Ok(o) => warnings.push(format!("ffmpeg failed for {id}: {}", String::from_utf8_lossy(&o.stderr).trim())),
                Err(e) => warnings.push(format!("running ffmpeg: {e}")),
            }
        }
        let shot = state.runtime.cine.project.as_ref().and_then(|p| p.shot(&range.shot)).cloned();
        let m = Manifest {
            format: hp_cine::FORMAT_VERSION,
            job_id: id.clone(),
            take: id.clone(),
            cseet_version: env!("CARGO_PKG_VERSION").into(),
            map_path: info.map.clone(),
            project_path: export.display().to_string(),
            created_unix: stamp,
            resolution: size,
            active_area: range.active_area,
            fps: info.fps,
            frames: idx.len() as u64,
            frame_pattern: "frame_%05d.png".into(),
            shots: shot.into_iter().collect(),
            frame_sha256: hashes,
            outputs: video.iter().map(|v| v.display().to_string()).collect(),
            warnings: vec![format!("in-game take: recorded frames {}..{} of {} (offset {off})", idx[0], idx[idx.len() - 1], rec_dir.display())],
            ..Manifest::default()
        };
        let mpath = dir.join("manifest.json");
        m.save(&mpath)?;
        let take = Take {
            id: id.clone(),
            shot: range.shot.clone(),
            dir: dir.clone(),
            video,
            manifest: Some(mpath),
            frames: idx.len() as u64,
            fps: info.fps,
            resolution: size,
            created_unix: stamp,
            rating: 0,
            notes: format!("in-game ({})", info.name),
            digest: m.take_digest(),
            status: "done".into(),
        };
        takes.push(serde_json::to_value(&take).unwrap_or(Value::Null));
        if let Some(p) = state.runtime.cine.project.as_mut() {
            p.add_take(take);
        }
    }
    Ok(json!({ "offset": off, "recorded_frames": frames.len(), "takes": takes, "warnings": warnings }))
}

/// Crops a recorded frame to the shot's image area (letterbox), scaled to the recording's real size.
fn crop_to_area(img: image::RgbaImage, area: [u32; 4], res: [u32; 2]) -> image::RgbaImage {
    let (w, h) = (img.width(), img.height());
    if area == [0, 0, res[0], res[1]] || res[0] == 0 || res[1] == 0 {
        return img;
    }
    let sx = |v: u32| (u64::from(v) * u64::from(w) / u64::from(res[0])) as u32;
    let sy = |v: u32| (u64::from(v) * u64::from(h) / u64::from(res[1])) as u32;
    let (x, y) = (sx(area[0]).min(w - 1), sy(area[1]).min(h - 1));
    let (cw, ch) = (sx(area[2]).clamp(1, w - x), sy(area[3]).clamp(1, h - y));
    image::imageops::crop_imm(&img, x, y, cw & !1, ch & !1).to_image()
}

pub(crate) fn methods_from(list: &[String]) -> R<Vec<Method>> {
    if list.is_empty() {
        return Ok(ExportOptions::default().methods);
    }
    list.iter().map(|s| Method::from_id(s).ok_or(format!("unknown method {s} (runtime, instance, camera_file, client_hook)"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_folder_check() {
        let g = Path::new(r"C:\Games\mod");
        assert!(inside(Path::new(r"C:\Games\mod\cfg"), g));
        assert!(inside(Path::new(r"c:\games\MOD"), g));
        assert!(!inside(Path::new(r"C:\Games\mod2\x"), g));
        assert!(!inside(Path::new(r"C:\proj\ingame"), g));
        assert_eq!(methods_from(&["cfg".into(), "vmf".into()]).unwrap(), vec![Method::Runtime, Method::Instance]);
        assert!(methods_from(&["x".into()]).is_err());
        let img = image::RgbaImage::new(1920, 1080);
        let c = crop_to_area(img.clone(), [0, 138, 1920, 804], [1920, 1080]);
        assert_eq!((c.width(), c.height()), (1920, 804));
        let half = crop_to_area(image::RgbaImage::new(960, 540), [0, 138, 1920, 804], [1920, 1080]);
        assert_eq!((half.width(), half.height()), (960, 402));
        assert_eq!(crop_to_area(img, [0, 0, 1920, 1080], [1920, 1080]).height(), 1080);
    }
}
