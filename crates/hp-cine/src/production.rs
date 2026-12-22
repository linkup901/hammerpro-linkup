//! Production (stage 7): takes (every render is a take, with a rating and notes, and one selected take per
//! shot), the project-level export manifest, the self-contained storyboard page and the edit-sequence export
//! (an ffmpeg concat of the selected takes with the music muxed in).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::project::CineProject;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Take {
    /// The render job id (unique).
    pub id: String,
    /// The shot it rendered (or `sequence`).
    pub shot: String,
    pub dir: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest: Option<PathBuf>,
    pub frames: u64,
    pub fps: u32,
    pub resolution: [u32; 2],
    pub created_unix: u64,
    /// 0 (unrated) to 5.
    pub rating: u8,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// One hash over every frame hash (equal for identical takes).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub digest: String,
    /// Done, cancelled or failed.
    pub status: String,
}

impl CineProject {
    pub fn take(&self, id: &str) -> Option<&Take> {
        self.takes.iter().find(|t| t.id == id)
    }

    pub fn take_mut(&mut self, id: &str) -> Option<&mut Take> {
        self.takes.iter_mut().find(|t| t.id == id)
    }

    pub fn takes_of(&self, shot: &str) -> Vec<&Take> {
        self.takes.iter().filter(|t| t.shot == shot).collect()
    }

    /// Records a take. A shot without a selected take selects its first finished one.
    pub fn add_take(&mut self, take: Take) {
        let (shot, id, done) = (take.shot.clone(), take.id.clone(), take.status == "done");
        if let Some(t) = self.take_mut(&id) {
            *t = take;
        } else {
            self.takes.push(take);
        }
        if done
            && let Some(s) = self.shot_mut(&shot)
            && s.selected_take.as_ref().is_none_or(|sel| sel.is_empty())
        {
            s.selected_take = Some(id);
        }
    }

    /// The selected take of a shot (or its newest finished take).
    pub fn selected_take(&self, shot: &str) -> Option<&Take> {
        let s = self.shot(shot)?;
        if let Some(id) = &s.selected_take
            && let Some(t) = self.take(id)
        {
            return Some(t);
        }
        self.takes.iter().rev().find(|t| t.shot == shot && t.status == "done")
    }
}

/// The project-level manifest: the sequence with each shot's selected take, the music and its markers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectManifest {
    pub format: u32,
    pub project: String,
    pub map: String,
    pub cseet_version: String,
    pub created_unix: u64,
    pub fps: u32,
    pub resolution: [u32; 2],
    pub shots: Vec<ManifestShot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub music: Option<crate::music::MusicTrack>,
    pub duration: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence_video: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ManifestShot {
    pub id: String,
    pub name: String,
    pub start: f64,
    pub duration: f64,
    pub timecode_in: String,
    pub timecode_out: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub take: Option<Take>,
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn project_manifest(p: &CineProject, version: &str, sequence_video: Option<&Path>) -> ProjectManifest {
    let fps = p.render.fps;
    let starts = crate::timeline::sequence_starts(p);
    let mut warnings = Vec::new();
    let shots: Vec<ManifestShot> = starts
        .iter()
        .filter_map(|(id, start)| {
            let s = p.shot(id)?;
            let take = p.selected_take(id).cloned();
            if take.is_none() {
                warnings.push(format!("shot {id}: no rendered take"));
            }
            warnings.extend(s.problems());
            Some(ManifestShot {
                id: id.clone(),
                name: s.name.clone(),
                start: *start,
                duration: s.duration(),
                timecode_in: crate::timeline::timecode(*start, fps),
                timecode_out: crate::timeline::timecode(start + s.duration(), fps),
                take,
            })
        })
        .collect();
    let duration = shots.last().map_or(0.0, |s| s.start + s.duration);
    if let Some(m) = &p.music
        && m.duration > 0.0
        && m.duration - m.offset < duration
    {
        warnings.push(format!("the music ({:.1} s after the offset) is shorter than the sequence ({duration:.1} s)", m.duration - m.offset));
    }
    ProjectManifest {
        format: crate::FORMAT_VERSION,
        project: p.name.clone(),
        map: p.map.as_ref().map(|m| m.display().to_string()).unwrap_or_default(),
        cseet_version: version.to_owned(),
        created_unix: unix_now(),
        fps,
        resolution: [p.render.width, p.render.height],
        shots,
        music: p.music.clone(),
        duration,
        sequence_video: sequence_video.map(|v| v.display().to_string()),
        warnings,
    }
}

/// The ffmpeg concat list of the selected takes in sequence order (`file '...'` lines) and the takes it uses.
/// Shots without a rendered video are listed in the error.
pub fn concat_list(p: &CineProject) -> Result<(String, Vec<PathBuf>), String> {
    let mut list = String::new();
    let mut files = Vec::new();
    let mut missing = Vec::new();
    for s in p.ordered() {
        let take = p.selected_take(&s.id);
        match take.and_then(|t| t.video.clone()).filter(|v| v.is_file()) {
            Some(v) => {
                let _ = writeln!(list, "file '{}'", v.display().to_string().replace('\\', "/").replace('\'', "'\\''"));
                // A take has a frame at 0 and one at its end; the next shot starts on that end frame, so each
                // take stops before its last frame and cuts stay on the shot times (and the music).
                if let Some(t) = take.filter(|t| t.frames > 1 && t.fps > 0) {
                    let _ = writeln!(list, "outpoint {:.6}", (t.frames - 1) as f64 / f64::from(t.fps));
                }
                files.push(v);
            }
            None => missing.push(s.id.clone()),
        }
    }
    if !missing.is_empty() {
        return Err(format!("these shots have no rendered video take: {}", missing.join(", ")));
    }
    if files.is_empty() {
        return Err("the sequence has no shots".into());
    }
    Ok((list, files))
}

/// The selected takes in sequence order with the frames each one gives the sequence: every frame but its end
/// frame (the next shot starts there). Call after [`concat_list`] (which reports missing takes).
pub fn sequence_inputs(p: &CineProject) -> Vec<(PathBuf, u64)> {
    p.ordered()
        .iter()
        .filter_map(|s| p.selected_take(&s.id))
        .filter_map(|t| t.video.clone().map(|v| (v, if t.frames > 1 { u64::from(t.frames) - 1 } else { 0 })))
        .collect()
}

/// ffmpeg arguments for the sequence: the takes cut with the concat filter (each trimmed to an exact frame
/// count, so every cut lands on its shot time and the length is the sum of the shots; the concat demuxer's
/// out points let a frame through at each cut), the music from its offset, cut to the picture length.
pub fn sequence_args(inputs: &[(PathBuf, u64)], music: Option<(&Path, f64, f64)>, out: &Path, fps: u32, crf: u32) -> Vec<String> {
    let mut a: Vec<String> = ["-y", "-hide_banner", "-loglevel", "error"].iter().map(|s| (*s).to_owned()).collect();
    let mut filter = String::new();
    let mut joined = String::new();
    for (i, (file, frames)) in inputs.iter().enumerate() {
        a.extend(["-i".to_owned(), file.display().to_string()]);
        let trim = if *frames > 0 { format!("trim=end_frame={frames},") } else { String::new() };
        let _ = write!(filter, "[{i}:v]{trim}setpts=PTS-STARTPTS[v{i}];");
        let _ = write!(joined, "[v{i}]");
    }
    let _ = write!(filter, "{joined}concat=n={}:v=1:a=0[v]", inputs.len());
    let total: u64 = inputs.iter().map(|(_, n)| *n).sum();
    if let Some((file, offset, volume)) = music {
        a.extend(["-ss".to_owned(), format!("{:.3}", offset.max(0.0)), "-i".to_owned(), file.display().to_string()]);
        a.extend(["-filter_complex".into(), filter, "-map".into(), "[v]".into(), "-map".into(), format!("{}:a:0", inputs.len())]);
        a.extend(["-af".into(), format!("volume={:.3}", volume.clamp(0.0, 4.0))]);
        a.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into(), "-shortest".into()]);
    } else {
        a.extend(["-filter_complex".into(), filter, "-map".into(), "[v]".into()]);
    }
    if total > 0 && inputs.iter().all(|(_, n)| *n > 0) {
        a.extend(["-frames:v".into(), total.to_string()]);
    }
    a.extend(["-r".into(), fps.max(1).to_string(), "-c:v".into(), "libx264".into(), "-pix_fmt".into(), "yuv420p".into()]);
    a.extend(["-crf".into(), crf.min(51).to_string(), "-movflags".into(), "+faststart".into()]);
    a.push(out.display().to_string());
    a
}

/// Escapes text for HTML.
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// One shot on the storyboard.
#[derive(Clone, Debug, Default)]
pub struct BoardShot {
    pub id: String,
    /// First, middle and last frame images, relative to the page.
    pub frames: [String; 3],
    /// The take's video, relative to the page.
    pub video: Option<String>,
    pub warnings: Vec<String>,
}

/// The storyboard: a self-contained HTML page (inline CSS and script, images next to it).
pub fn storyboard_html(p: &CineProject, shots: &[BoardShot], sequence_video: Option<&str>, version: &str) -> String {
    let fps = p.render.fps;
    let starts = crate::timeline::sequence_starts(p);
    let mut h = String::new();
    let _ = write!(
        h,
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{name} storyboard</title><style>\
body{{font-family:Segoe UI,Arial,sans-serif;background:#141414;color:#ddd;margin:24px}}h1{{font-weight:500}}\
.shot{{background:#1e1e1e;border-radius:8px;padding:16px;margin:16px 0}}.frames{{display:flex;gap:8px;flex-wrap:wrap}}\
.frames figure{{margin:0}}.frames img{{width:320px;border-radius:4px;display:block}}figcaption{{font-size:12px;color:#999}}\
table{{border-collapse:collapse;font-size:12px;margin-top:8px}}td,th{{border:1px solid #333;padding:3px 8px;text-align:right}}\
.warn{{color:#f0b040}}button{{background:#2d6cdf;color:#fff;border:0;border-radius:4px;padding:5px 10px;cursor:pointer}}\
video{{width:640px;max-width:100%;border-radius:4px;margin-top:8px}}.meta{{color:#999;font-size:13px}}code{{color:#9cf}}\
</style></head><body><h1>{name}</h1><p class=\"meta\">{map} &middot; {w}x{hh} &middot; {fps} fps &middot; CSEET {ver}</p>",
        name = esc(&p.name),
        map = esc(&p.map.as_ref().map(|m| m.display().to_string()).unwrap_or_default()),
        w = p.render.width,
        hh = p.render.height,
        ver = esc(version),
    );
    if let Some(v) = sequence_video {
        let _ = write!(h, "<h2>Sequence</h2><video controls src=\"{}\"></video>", esc(v));
    }
    if let Some(m) = &p.music {
        let _ = write!(
            h,
            "<h2>Music</h2><p class=\"meta\">{} &middot; offset {:.2} s &middot; {} markers</p><table><tr><th>#</th><th>timecode</th><th>seconds</th><th>label</th><th>kind</th></tr>",
            esc(&m.file.display().to_string()),
            m.offset,
            m.markers.len()
        );
        for (i, mk) in m.markers.iter().enumerate() {
            let _ = write!(
                h,
                "<tr><td>{}</td><td>{}</td><td>{:.3}</td><td>{}</td><td>{}</td></tr>",
                i + 1,
                crate::timeline::timecode(mk.time - m.offset, fps),
                mk.time,
                esc(&mk.label),
                esc(&mk.kind)
            );
        }
        h.push_str("</table>");
    }
    for (id, start) in &starts {
        let Some(s) = p.shot(id) else { continue };
        let b = shots.iter().find(|b| &b.id == id).cloned().unwrap_or_default();
        let take = p.selected_take(id);
        let _ = write!(
            h,
            "<div class=\"shot\" id=\"{id}\"><h2>{name} <span class=\"meta\">({id}, {interp}, {d:.2} s, {tin} to {tout})</span></h2>",
            id = esc(id),
            name = esc(&s.name),
            interp = s.interpolation.id(),
            d = s.duration(),
            tin = crate::timeline::timecode(*start, fps),
            tout = crate::timeline::timecode(start + s.duration(), fps),
        );
        let cmd = format!("cinematic_select_shot {{\"shot\":\"{}\"}}", id);
        let _ = write!(
            h,
            "<p><button onclick=\"navigator.clipboard.writeText(this.dataset.cmd);this.textContent='Copied: paste it to CSEET (MCP)'\" data-cmd=\"{}\">Open in CSEET</button> <code>{}</code></p>",
            esc(&cmd),
            esc(&cmd)
        );
        h.push_str("<div class=\"frames\">");
        for (img, cap) in b.frames.iter().zip(["first", "middle", "last"]) {
            if !img.is_empty() {
                let _ = write!(h, "<figure><img src=\"{}\" alt=\"{cap}\"><figcaption>{cap}</figcaption></figure>", esc(img));
            }
        }
        h.push_str("</div>");
        if let Some(v) = &b.video {
            let _ = write!(h, "<video controls src=\"{}\"></video>", esc(v));
        }
        if let Some(t) = take {
            let _ = write!(
                h,
                "<p class=\"meta\">Take {} &middot; {} frames &middot; rating {}/5{}</p>",
                esc(&t.id),
                t.frames,
                t.rating,
                if t.notes.is_empty() { String::new() } else { format!(" &middot; {}", esc(&t.notes)) }
            );
        } else {
            h.push_str("<p class=\"meta\">Not rendered yet.</p>");
        }
        let extras = [
            s.dof.as_ref().filter(|d| d.enabled).map(|d| format!("depth of field f/{:.1}{}", d.f_stop, if d.autofocus { ", autofocus" } else { "" })),
            s.motion_blur.as_ref().filter(|m| m.enabled).map(|m| format!("motion blur {:.0} degrees x{}", m.shutter_angle, m.samples)),
            (!s.env.is_empty()).then(|| format!("{} environment keys", s.env.keys.len())),
        ];
        let extras: Vec<String> = extras.into_iter().flatten().collect();
        if !extras.is_empty() {
            let _ = write!(h, "<p class=\"meta\">{}</p>", esc(&extras.join(" · ")));
        }
        h.push_str("<table><tr><th>#</th><th>time</th><th>timecode</th><th>x</th><th>y</th><th>z</th><th>pitch</th><th>yaw</th><th>roll</th><th>fov</th><th>focus</th></tr>");
        let opt = |v: Option<f64>| v.map_or_else(|| "&ndash;".to_owned(), |x| format!("{x:.1}"));
        for (i, k) in s.keyframes.iter().enumerate() {
            let _ = write!(
                h,
                "<tr><td>{}</td><td>{:.3}</td><td>{}</td><td>{:.0}</td><td>{:.0}</td><td>{:.0}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                i,
                k.time,
                crate::timeline::timecode(start + k.time, fps),
                k.position.x,
                k.position.y,
                k.position.z,
                opt(k.rotation.map(|r| r[0])),
                opt(k.rotation.map(|r| r[1])),
                opt(k.roll),
                opt(k.fov),
                opt(k.focus)
            );
        }
        h.push_str("</table>");
        let mut warns = b.warnings.clone();
        warns.extend(s.problems());
        for w in warns {
            let _ = write!(h, "<p class=\"warn\">&#9888; {}</p>", esc(&w));
        }
        h.push_str("</div>");
    }
    h.push_str("</body></html>\n");
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::{Keyframe, Shot};

    fn project() -> CineProject {
        let mut p = CineProject { name: "demo <1>".into(), ..CineProject::default() };
        for id in ["a", "b"] {
            let mut s = Shot::new(id, id);
            s.keyframes = vec![Keyframe::default(), Keyframe { time: 2.0, ..Keyframe::default() }];
            p.shots.push(s);
        }
        p
    }

    #[test]
    fn takes_select_rate_and_manifest() {
        let mut p = project();
        p.add_take(Take { id: "job1".into(), shot: "a".into(), status: "done".into(), ..Take::default() });
        p.add_take(Take { id: "job2".into(), shot: "a".into(), status: "done".into(), rating: 4, ..Take::default() });
        assert_eq!(p.shot("a").unwrap().selected_take.as_deref(), Some("job1"), "first finished take is selected");
        p.shot_mut("a").unwrap().selected_take = Some("job2".into());
        assert_eq!(p.selected_take("a").unwrap().rating, 4);
        assert_eq!(p.takes_of("a").len(), 2);
        let m = project_manifest(&p, "test", None);
        assert_eq!(m.shots.len(), 2);
        assert_eq!(m.shots[1].timecode_in, "00:00:02:00");
        assert!(m.warnings.iter().any(|w| w.contains("shot b: no rendered take")));
        assert_eq!(m.duration, 4.0);
        assert!(concat_list(&p).is_err(), "no videos yet");
        let dir = std::env::temp_dir().join(format!("hp-cine-concat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (i, id) in ["a", "b"].into_iter().enumerate() {
            let v = dir.join(format!("{id}.mp4"));
            std::fs::write(&v, b"x").unwrap();
            p.add_take(Take { id: format!("v{i}"), shot: id.into(), status: "done".into(), video: Some(v), frames: 49, fps: 24, ..Take::default() });
            p.shot_mut(id).unwrap().selected_take = Some(format!("v{i}"));
        }
        let (list, files) = concat_list(&p).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(list.matches("outpoint 2.000000").count(), 2, "{list}");
        assert_eq!(sequence_inputs(&p).iter().map(|(_, n)| n).sum::<u64>(), 96);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn storyboard_and_sequence_args() {
        let p = project();
        let html = storyboard_html(&p, &[BoardShot { id: "a".into(), frames: ["a/0.jpg".into(), String::new(), String::new()], ..BoardShot::default() }], None, "1.0");
        assert!(html.starts_with("<!DOCTYPE html>") && html.contains("demo &lt;1&gt;"));
        assert!(html.contains("a/0.jpg") && html.contains("cinematic_select_shot"));
        assert!(!html.contains("http"), "self-contained: no external links");
        let inputs = [(PathBuf::from("a.mp4"), 48), (PathBuf::from("b.mp4"), 120)];
        let a = sequence_args(&inputs, Some((Path::new("m.wav"), 1.5, 1.0)), Path::new("o.mp4"), 24, 18);
        let s = a.join(" ");
        assert!(s.contains("-i a.mp4 -i b.mp4 -ss 1.500 -i m.wav") && s.contains("-shortest") && s.ends_with("o.mp4"), "{s}");
        assert!(s.contains("[0:v]trim=end_frame=48,setpts=PTS-STARTPTS[v0];[1:v]trim=end_frame=120,"), "{s}");
        assert!(s.contains("[v0][v1]concat=n=2:v=1:a=0[v]") && s.contains("-map 2:a:0") && s.contains("-frames:v 168"), "{s}");
        let silent = sequence_args(&inputs, None, Path::new("o.mp4"), 24, 18).join(" ");
        assert!(!silent.contains("aac") && silent.contains("-map [v]"), "{silent}");
    }
}
