//! Cinematic production in the editor (stage 7): importing music, its waveform peaks (cached), markers (import,
//! beat detection), music playback in sync with the preview, the storyboard page, the project manifest and the
//! edit-sequence export. The file formats and maths are in `hp_cine::{music, production}`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hp_app::AppState;
use hp_cine::music::{Marker, MusicTrack, PeaksCache};
use hp_cine::production::{BoardShot, ProjectManifest};

use super::jobs;
use super::render::{self, R};

/// Peaks per second kept in the waveform cache.
pub(crate) const PEAKS_PER_SECOND: u32 = 200;

struct Loaded {
    path: PathBuf,
    key: Option<(u64, u64)>,
    sound: Arc<hp_audio::Sound>,
    mono: Arc<Vec<f32>>,
    peaks: Arc<PeaksCache>,
}

static AUDIO: Mutex<Option<Loaded>> = Mutex::new(None);

fn mono_of(s: &hp_audio::Sound) -> Vec<f32> {
    let ch = usize::from(s.channels.max(1));
    s.samples.chunks(ch).map(|c| c.iter().sum::<f32>() / ch as f32).collect()
}

/// The decoded music of the project (decoded once, peaks from the cache file when it matches).
fn loaded(path: &Path) -> R<(Arc<hp_audio::Sound>, Arc<Vec<f32>>, Arc<PeaksCache>)> {
    let key = hp_cine::music::file_key(path);
    {
        let g = AUDIO.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(l) = g.as_ref().filter(|l| l.path == path && l.key == key) {
            return Ok((l.sound.clone(), l.mono.clone(), l.peaks.clone()));
        }
    }
    let bytes = std::fs::read(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let hint = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let sound = hp_audio::decode(&bytes, &hint).map_err(|e| format!("decoding {}: {e}", path.display()))?;
    let mono = mono_of(&sound);
    let peaks = match PeaksCache::load_valid(path) {
        Some(c) => c,
        None => {
            let c = PeaksCache::build(path, &mono, sound.rate, PEAKS_PER_SECOND);
            if let Err(e) = c.save(path) {
                log::warn!("cinematic: {e}");
            }
            c
        }
    };
    let l = Loaded { path: path.to_path_buf(), key, sound: Arc::new(sound), mono: Arc::new(mono), peaks: Arc::new(peaks) };
    let out = (l.sound.clone(), l.mono.clone(), l.peaks.clone());
    *AUDIO.lock().unwrap_or_else(|e| e.into_inner()) = Some(l);
    Ok(out)
}

/// The waveform peaks of the project's music, if any (decodes on first use).
pub(crate) fn peaks(state: &AppState) -> Option<Arc<PeaksCache>> {
    let m = state.runtime.cine.project.as_ref()?.music.as_ref()?;
    loaded(&m.file).ok().map(|l| l.2)
}

fn proj_dir(state: &AppState) -> R<PathBuf> {
    jobs::project_dir(state).ok_or_else(|| "save the project (or the map) first: production files go next to it".to_owned())
}

/// Imports an audio file (MP3, WAV, OGG): copies it into `<project folder>/audio/`, decodes it, builds the
/// peaks cache and makes it the project's music. Keeps existing markers unless `keep_markers` is false.
pub(crate) fn import_audio(state: &mut AppState, src: &Path, offset: f64, keep_markers: bool) -> R<MusicTrack> {
    let ext = src.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if !["mp3", "wav", "ogg"].contains(&ext.as_str()) {
        return Err(format!("{}: use an MP3, WAV or OGG file", src.display()));
    }
    let dir = proj_dir(state)?.join("audio");
    std::fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    let name = src.file_name().ok_or("the audio file has no name")?;
    let dst = dir.join(name);
    if std::fs::canonicalize(src).ok() != std::fs::canonicalize(&dst).ok() {
        std::fs::copy(src, &dst).map_err(|e| format!("copying {} to {}: {e}", src.display(), dst.display()))?;
    }
    let (sound, _, _) = loaded(&dst)?;
    let p = state.runtime.cine.project.as_mut().ok_or("no cinematic project is open")?;
    let markers = if keep_markers { p.music.as_ref().map(|m| m.markers.clone()).unwrap_or_default() } else { Vec::new() };
    let track = MusicTrack { file: dst, offset: offset.max(0.0), volume: 1.0, markers, duration: sound.duration() };
    state.runtime.cine.edit_label = Some("import music".into());
    p.music = Some(track.clone());
    state.runtime.cine.dirty = true;
    Ok(track)
}

fn music_mut(state: &mut AppState) -> R<&mut MusicTrack> {
    state.runtime.cine.dirty = true;
    state.runtime.cine.project.as_mut().ok_or("no cinematic project is open")?.music.as_mut().ok_or_else(|| "the project has no music (cinematic_import_audio)".to_owned())
}

/// Imports markers (CSV, JSON or Audacity labels). `replace` drops the existing ones.
pub(crate) fn import_markers(state: &mut AppState, file: &Path, replace: bool) -> R<usize> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("reading {}: {e}", file.display()))?;
    let list = hp_cine::music::parse_markers(&text, &file.display().to_string())?;
    let n = list.len();
    state.runtime.cine.edit_label = Some("import markers".into());
    let m = music_mut(state)?;
    if replace {
        m.markers.clear();
    }
    m.markers.extend(list);
    m.sort();
    Ok(n)
}

/// Finds beats/onsets in the music (approximate energy detector) and adds them as `onset` markers.
pub(crate) fn detect_beats(state: &mut AppState, sensitivity: f64, min_gap: f64, replace: bool) -> R<Vec<f64>> {
    let file = state.runtime.cine.project.as_ref().and_then(|p| p.music.as_ref()).map(|m| m.file.clone()).ok_or("the project has no music")?;
    let (sound, mono, _) = loaded(&file)?;
    let onsets = hp_cine::music::detect_onsets(&mono, sound.rate, sensitivity, min_gap);
    state.runtime.cine.edit_label = Some("detect beats".into());
    let m = music_mut(state)?;
    if replace {
        m.markers.retain(|k| k.kind != "onset");
    }
    m.markers.extend(onsets.iter().map(|t| Marker { time: *t, label: String::new(), kind: "onset".into() }));
    m.sort();
    Ok(onsets)
}

/// Starts or stops the music in sync with preview playback at sequence time `t`.
pub(crate) fn music_sync(state: &AppState, t: Option<f64>) {
    let Some(m) = state.runtime.cine.project.as_ref().and_then(|p| p.music.as_ref()) else { return };
    match t {
        Some(t) if state.runtime.cine.music_on => {
            if let Ok((sound, _, _)) = loaded(&m.file) {
                hp_audio::play(&sound, (m.offset + t).max(0.0), None, false, m.volume.clamp(0.0, 4.0) as f32);
            }
        }
        _ => {
            if hp_audio::is_playing() {
                hp_audio::stop();
            }
        }
    }
}

/// `path` relative to `base` with forward slashes (for links in the storyboard page).
pub(crate) fn relative(path: &Path, base: &Path) -> String {
    let p: Vec<_> = path.components().collect();
    let b: Vec<_> = base.components().collect();
    let common = p.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if common == 0 {
        return path.display().to_string().replace('\\', "/");
    }
    let mut out: Vec<String> = std::iter::repeat_n("..".to_owned(), b.len() - common).collect();
    out.extend(p[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    out.join("/")
}

/// Writes the storyboard: `<project folder>/storyboard.html` plus `storyboard/` with first, middle and last
/// frames of every shot (captured now, effects included) at `width` pixels.
pub(crate) fn export_storyboard(state: &mut AppState, width: u32, out: Option<PathBuf>) -> R<PathBuf> {
    let page = match out {
        Some(p) => p,
        None => proj_dir(state)?.join("storyboard.html"),
    };
    let base = page.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = page.file_stem().map_or_else(|| "storyboard".to_owned(), |s| s.to_string_lossy().into_owned());
    let img_dir = base.join(&stem);
    std::fs::create_dir_all(&img_dir).map_err(|e| format!("creating {}: {e}", img_dir.display()))?;
    let p = state.runtime.cine.project.clone().ok_or("no cinematic project is open")?;
    let w = width.clamp(160, 1920);
    let h = ((f64::from(w) * f64::from(p.render.height) / f64::from(p.render.width.max(1))).round() as u32).max(16) & !1;
    let fps = p.render.fps;
    let mut board = Vec::new();
    if state.gfx.is_some() {
        render::begin(state);
        let wait = p.render.asset_wait_seconds.min(60.0);
        render::wait_ready(state, wait, Some(0.0));
    }
    let starts = hp_cine::timeline::sequence_starts(&p);
    for (id, start) in &starts {
        let Some(s) = p.shot(id) else { continue };
        let mut b = BoardShot { id: id.clone(), ..BoardShot::default() };
        if !s.keyframes.is_empty() && state.gfx.is_some() {
            let d = s.duration();
            for (i, t) in [0.0, d * 0.5, d].into_iter().enumerate() {
                let img = super::effects::render_shot_frame(state, render::SCOUT_VIEW, s, t, start + t, fps, [w, h], true);
                match img {
                    Ok(img) => {
                        let file = img_dir.join(format!("{}_{}.jpg", hp_cine::queue::safe_name(id), ["first", "middle", "last"][i]));
                        std::fs::write(&file, render::jpg_bytes(&img, 85)?).map_err(|e| format!("writing {}: {e}", file.display()))?;
                        b.frames[i] = relative(&file, &base);
                    }
                    Err(e) => b.warnings.push(format!("capture at {t:.2} s failed: {e}")),
                }
            }
        }
        if let Some(v) = p.selected_take(id).and_then(|t| t.video.clone()).filter(|v| v.is_file()) {
            b.video = Some(relative(&v, &base));
        }
        board.push(b);
    }
    if state.gfx.is_some() {
        render::end(state);
    }
    let seq = base.join("final").join("sequence.mp4");
    let seq_rel = seq.is_file().then(|| relative(&seq, &base));
    let html = hp_cine::production::storyboard_html(&p, &board, seq_rel.as_deref(), env!("CARGO_PKG_VERSION"));
    std::fs::write(&page, html).map_err(|e| format!("writing {}: {e}", page.display()))?;
    Ok(page)
}

/// The project manifest (sequence, selected takes, music), written to `<project folder>/export_manifest.json`.
pub(crate) fn export_manifest(state: &AppState, out: Option<PathBuf>) -> R<(PathBuf, ProjectManifest)> {
    let p = state.runtime.cine.project.as_ref().ok_or("no cinematic project is open")?;
    let dir = proj_dir(state)?;
    let seq = dir.join("final").join("sequence.mp4");
    let m = hp_cine::production::project_manifest(p, &format!("CSEET {}", env!("CARGO_PKG_VERSION")), seq.is_file().then_some(seq.as_path()));
    let path = out.unwrap_or_else(|| dir.join("export_manifest.json"));
    std::fs::write(&path, serde_json::to_string_pretty(&m).unwrap_or_default()).map_err(|e| format!("writing {}: {e}", path.display()))?;
    Ok((path, m))
}

/// The edit sequence: the selected takes in order (re-encoded, frame exact) with the music muxed in, to
/// `<project folder>/final/sequence.mp4`. Needs ffmpeg (the project's, or on PATH); never downloads it.
pub(crate) fn export_sequence(state: &AppState, with_music: bool) -> R<PathBuf> {
    let p = state.runtime.cine.project.as_ref().ok_or("no cinematic project is open")?;
    let ffmpeg = jobs::find_ffmpeg(p.render.ffmpeg.as_deref()).ok_or("ffmpeg was not found (set render.ffmpeg or add it to PATH); it is never downloaded")?;
    let (list, _) = hp_cine::production::concat_list(p)?;
    let dir = proj_dir(state)?.join("final");
    std::fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    let list_file = dir.join("sequence.txt");
    std::fs::write(&list_file, list).map_err(|e| format!("writing {}: {e}", list_file.display()))?;
    let out = dir.join("sequence.mp4");
    let music = p.music.as_ref().filter(|m| with_music && m.file.is_file()).map(|m| (m.file.as_path(), m.offset, m.volume));
    let args = hp_cine::production::sequence_args(&hp_cine::production::sequence_inputs(p), music, &out, p.render.fps, p.render.crf);
    let mut cmd = std::process::Command::new(&ffmpeg);
    cmd.args(&args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let o = cmd.output().map_err(|e| format!("running ffmpeg: {e}"))?;
    if !o.status.success() || !out.is_file() {
        return Err(format!("ffmpeg failed: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_links() {
        let base = Path::new("C:/p");
        assert_eq!(relative(Path::new("C:/p/renders/a/a.mp4"), base), "renders/a/a.mp4");
        assert_eq!(relative(Path::new("C:/q/x.mp4"), base), "../q/x.mp4");
    }

    #[test]
    fn audio_import_markers_and_beats() {
        let dir = std::env::temp_dir().join(format!("cine-prod-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("click.wav");
        std::fs::write(&wav, hp_cine::music::wav_bytes(&hp_cine::music::click_track(120.0, 4.0, 22050, 4), 22050)).unwrap();
        let mut s = hp_app::testing::test_state();
        s.runtime.cine.project = Some(hp_cine::CineProject::default());
        s.runtime.cine.path = Some(dir.join("p.cine.json"));
        let t = import_audio(&mut s, &wav, 0.0, true).unwrap();
        assert!(t.file.starts_with(dir.join("audio")) && (t.duration - 4.0).abs() < 0.01);
        assert!(hp_cine::music::peaks_cache_path(&t.file).is_file(), "peaks cached");
        let beats = detect_beats(&mut s, 1.5, 0.2, true).unwrap();
        assert!((7..=8).contains(&beats.len()), "{beats:?}");
        let labels = dir.join("labels.txt");
        std::fs::write(&labels, "0.5\t0.5\tA\n1.0\t1.0\tB\n").unwrap();
        assert_eq!(import_markers(&mut s, &labels, false).unwrap(), 2);
        assert_eq!(s.runtime.cine.project.as_ref().unwrap().music.as_ref().unwrap().markers.len(), beats.len() + 2);
        assert!(peaks(&s).is_some());
        let (path, m) = export_manifest(&s, None).unwrap();
        assert!(path.is_file() && m.music.is_some());
        let _ = std::fs::remove_dir_all(dir);
    }
}
