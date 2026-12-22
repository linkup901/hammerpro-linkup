//! Music and markers (stage 7): the project's music track, beat/marker lists (imported from CSV, JSON or
//! Audacity label files, added by hand, or found by a simple energy onset detector), snapping to markers
//! and a cached waveform peaks table.
//!
//! Decoding audio is not done here (the app uses `hp-audio`); this module works on mono f32 samples.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marker {
    /// Seconds on the music timeline.
    pub time: f64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// `beat`, `bar`, `cue`, `onset` or anything the user types.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MusicTrack {
    /// The audio file (copied into `<project folder>/audio/` on import).
    pub file: PathBuf,
    /// Seconds into the audio where the sequence starts.
    pub offset: f64,
    /// Linear gain for preview and the sequence export.
    pub volume: f64,
    pub markers: Vec<Marker>,
    /// Length of the audio in seconds (filled on import).
    pub duration: f64,
}

impl Default for MusicTrack {
    fn default() -> Self {
        Self { file: PathBuf::new(), offset: 0.0, volume: 1.0, markers: Vec::new(), duration: 0.0 }
    }
}

impl MusicTrack {
    pub fn sort(&mut self) {
        self.markers.retain(|m| m.time.is_finite() && m.time >= 0.0);
        self.markers.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    /// Marker times on the sequence timeline (music time minus the offset).
    pub fn marker_times(&self) -> Vec<f64> {
        self.markers.iter().map(|m| m.time - self.offset).collect()
    }
}

/// The nearest of `targets` within `tolerance` of `t` (None: no snap).
pub fn snap(t: f64, targets: &[f64], tolerance: f64) -> Option<f64> {
    targets
        .iter()
        .copied()
        .filter(|x| x.is_finite() && (x - t).abs() <= tolerance)
        .min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
}

/// Parses a marker file: Audacity labels (`start<TAB>end<TAB>label`), CSV (`time[,label[,kind]]`, a header row
/// is skipped, `;` also separates) or JSON (an array of numbers, or of objects with `time`/`label`/`kind`, or
/// an object with a `markers` array). Timecodes `mm:ss.xxx` and `hh:mm:ss.xxx` are accepted in text files.
pub fn parse_markers(text: &str, hint: &str) -> Result<Vec<Marker>, String> {
    let t = text.trim_start_matches('\u{feff}').trim();
    let ext = hint.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let mut out = if ext == "json" || t.starts_with('[') || t.starts_with('{') { parse_json(t)? } else { parse_text(t)? };
    out.retain(|m| m.time.is_finite() && m.time >= 0.0);
    out.sort_by(|a, b| a.time.total_cmp(&b.time));
    Ok(out)
}

fn parse_json(t: &str) -> Result<Vec<Marker>, String> {
    let v: serde_json::Value = serde_json::from_str(t).map_err(|e| format!("marker JSON: {e}"))?;
    let arr = match &v {
        serde_json::Value::Array(a) => a.clone(),
        serde_json::Value::Object(o) => o
            .get("markers")
            .and_then(|m| m.as_array())
            .cloned()
            .ok_or("marker JSON: expected an array or an object with \"markers\"")?,
        _ => return Err("marker JSON: expected an array".into()),
    };
    arr.iter()
        .map(|x| match x {
            serde_json::Value::Number(n) => Ok(Marker { time: n.as_f64().unwrap_or(f64::NAN), ..Marker::default() }),
            serde_json::Value::Object(o) => Ok(Marker {
                time: o.get("time").and_then(serde_json::Value::as_f64).ok_or("marker JSON: an entry has no time")?,
                label: o.get("label").and_then(|l| l.as_str()).unwrap_or("").to_owned(),
                kind: o.get("kind").and_then(|l| l.as_str()).unwrap_or("").to_owned(),
            }),
            _ => Err("marker JSON: entries must be numbers or objects".to_owned()),
        })
        .collect()
}

/// Seconds from `12.5`, `01:02.5` or `1:02:03.25`.
pub fn parse_time(s: &str) -> Option<f64> {
    let s = s.trim().trim_matches('"');
    if s.is_empty() {
        return None;
    }
    let mut total = 0.0;
    for part in s.split(':') {
        let v: f64 = part.trim().parse().ok()?;
        total = total * 60.0 + v;
    }
    total.is_finite().then_some(total)
}

fn parse_text(t: &str) -> Result<Vec<Marker>, String> {
    let mut out = Vec::new();
    for (n, line) in t.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('\\') {
            // Audacity writes spectral lines starting with a backslash.
            continue;
        }
        let cols: Vec<&str> = if line.contains('\t') {
            line.split('\t').collect()
        } else if line.contains(';') {
            line.split(';').collect()
        } else {
            line.split(',').collect()
        };
        let Some(time) = parse_time(cols[0]) else {
            if n == 0 {
                continue; // header row
            }
            return Err(format!("marker file line {}: no time in \"{line}\"", n + 1));
        };
        // Audacity: start, end, label. CSV: time, label, kind.
        let audacity = line.contains('\t') && cols.len() >= 2 && parse_time(cols[1]).is_some();
        let (label, kind) = if audacity {
            (cols.get(2).copied().unwrap_or(""), "")
        } else {
            (cols.get(1).copied().unwrap_or(""), cols.get(2).copied().unwrap_or(""))
        };
        out.push(Marker { time, label: label.trim().trim_matches('"').to_owned(), kind: kind.trim().trim_matches('"').to_owned() });
    }
    Ok(out)
}

/// Markers as CSV (`time,label,kind`).
pub fn markers_csv(markers: &[Marker]) -> String {
    let mut s = String::from("time,label,kind\n");
    for m in markers {
        s.push_str(&format!("{:.4},{},{}\n", m.time, m.label.replace(',', " "), m.kind.replace(',', " ")));
    }
    s
}

/// A simple, approximate beat/onset detector (energy flux, no spectrum). The signal is cut into 1024-sample
/// windows (hop 512); an onset is a window whose energy rise over the previous one is a local maximum, stands
/// `sensitivity` standard deviations above the mean rise in about one second around it, reaches `0.1 x sensitivity`
/// of the strongest rise in the file, and comes at least `min_gap` seconds after the previous onset. Works well on clicks, drums and strong attacks; it is not a tempo tracker.
pub fn detect_onsets(samples: &[f32], rate: u32, sensitivity: f64, min_gap: f64) -> Vec<f64> {
    const WIN: usize = 1024;
    const HOP: usize = 512;
    let rate = rate.max(1);
    if samples.len() < WIN {
        return Vec::new();
    }
    let energy: Vec<f64> = (0..=(samples.len() - WIN) / HOP)
        .map(|i| samples[i * HOP..i * HOP + WIN].iter().map(|s| f64::from(*s) * f64::from(*s)).sum::<f64>() / WIN as f64)
        .collect();
    let flux: Vec<f64> = (0..energy.len()).map(|i| if i == 0 { 0.0 } else { (energy[i] - energy[i - 1]).max(0.0) }).collect();
    let around = ((f64::from(rate) / HOP as f64) * 0.5).ceil() as usize;
    let sens = if sensitivity.is_finite() { sensitivity.clamp(0.5, 20.0) } else { 1.5 };
    // A global floor (a share of the strongest rise) drops slow swells and beating between sustained notes.
    let peak_floor = flux.iter().copied().fold(0.0, f64::max) * (0.1 * sens).min(0.9);
    let mut out: Vec<f64> = Vec::new();
    for i in 1..flux.len() {
        let lo = i.saturating_sub(around);
        let hi = (i + around + 1).min(flux.len());
        let n = (hi - lo) as f64;
        let mean = flux[lo..hi].iter().sum::<f64>() / n;
        let sd = (flux[lo..hi].iter().map(|f| (f - mean) * (f - mean)).sum::<f64>() / n).sqrt();
        let is_max = flux[i] >= flux[i - 1] && (i + 1 >= flux.len() || flux[i] > flux[i + 1]);
        if is_max && flux[i] > mean + sens * sd && flux[i] > peak_floor && flux[i] > 1e-9 {
            // Window i covers [i*HOP, i*HOP+WIN): the new energy arrived in its last hop.
            let t = (i * HOP + HOP) as f64 / f64::from(rate);
            if out.last().is_none_or(|p| t - p >= min_gap) {
                out.push(t);
            }
        }
    }
    out
}

/// Min/max peaks of mono samples in `bins` columns.
pub fn compute_peaks(samples: &[f32], bins: usize) -> Vec<(f32, f32)> {
    let bins = bins.max(1);
    if samples.is_empty() {
        return vec![(0.0, 0.0); bins];
    }
    (0..bins)
        .map(|b| {
            let lo = (b * samples.len() / bins).min(samples.len() - 1);
            let hi = ((b + 1) * samples.len() / bins).max(lo + 1).min(samples.len());
            samples[lo..hi].iter().fold((f32::MAX, f32::MIN), |(mn, mx), s| (mn.min(*s), mx.max(*s)))
        })
        .map(|(a, b)| if a > b { (0.0, 0.0) } else { (a, b) })
        .collect()
}

/// A waveform peaks cache stored next to the audio (`<file>.peaks.json`), keyed by the audio file's size and
/// modification time so it is rebuilt when the audio changes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PeaksCache {
    pub source_len: u64,
    pub source_mtime: u64,
    pub sample_rate: u32,
    pub duration: f64,
    /// Peaks per second of audio.
    pub resolution: u32,
    pub peaks: Vec<(f32, f32)>,
}

pub fn file_key(path: &Path) -> Option<(u64, u64)> {
    let md = std::fs::metadata(path).ok()?;
    let mtime = md.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64;
    Some((md.len(), mtime))
}

pub fn peaks_cache_path(audio: &Path) -> PathBuf {
    let name = audio.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    audio.with_file_name(format!("{name}.peaks.json"))
}

impl PeaksCache {
    pub fn build(audio: &Path, mono: &[f32], rate: u32, resolution: u32) -> Self {
        let (len, mtime) = file_key(audio).unwrap_or((0, 0));
        let duration = mono.len() as f64 / f64::from(rate.max(1));
        let bins = ((duration * f64::from(resolution.max(1))).ceil() as usize).max(1);
        Self { source_len: len, source_mtime: mtime, sample_rate: rate, duration, resolution: resolution.max(1), peaks: compute_peaks(mono, bins) }
    }

    /// The cached peaks for `audio` if the cache file exists and matches the audio file.
    pub fn load_valid(audio: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(peaks_cache_path(audio)).ok()?;
        let c: Self = serde_json::from_str(&text).ok()?;
        let (len, mtime) = file_key(audio)?;
        (c.source_len == len && c.source_mtime == mtime).then_some(c)
    }

    pub fn save(&self, audio: &Path) -> Result<(), String> {
        let p = peaks_cache_path(audio);
        std::fs::write(&p, serde_json::to_string(self).unwrap_or_default()).map_err(|e| format!("writing {}: {e}", p.display()))
    }

    /// Peaks between two times (seconds of audio), resampled to `columns` (min of mins, max of maxes).
    pub fn range(&self, from: f64, to: f64, columns: usize) -> Vec<(f32, f32)> {
        let n = self.peaks.len();
        let res = f64::from(self.resolution);
        let cols = columns.max(1);
        (0..cols)
            .map(|c| {
                let a = from + (to - from) * c as f64 / cols as f64;
                let b = from + (to - from) * (c + 1) as f64 / cols as f64;
                if b < 0.0 {
                    return (0.0, 0.0);
                }
                let lo = (a * res).floor().max(0.0) as usize;
                let hi = ((b * res).ceil().max(0.0) as usize).max(lo + 1);
                if lo >= n {
                    return (0.0, 0.0);
                }
                self.peaks[lo..hi.min(n)].iter().fold((0.0f32, 0.0f32), |(mn, mx), p| (mn.min(p.0), mx.max(p.1)))
            })
            .collect()
    }
}

/// A click track: `bpm` clicks (short decaying tone bursts, accented every `per_bar`) for `seconds`, mono.
/// Used by tests and as a royalty-free demo track.
pub fn click_track(bpm: f64, seconds: f64, rate: u32, per_bar: u32) -> Vec<f32> {
    let n = (seconds * f64::from(rate)).max(0.0) as usize;
    let mut out = vec![0.0f32; n];
    let period = 60.0 / bpm.max(1.0);
    let click_len = (0.03 * f64::from(rate)) as usize;
    let mut k = 0u32;
    let mut t = 0.0;
    while t < seconds {
        let start = (t * f64::from(rate)).round() as usize;
        let accent = per_bar > 0 && k % per_bar == 0;
        let (freq, amp) = if accent { (1500.0, 0.9) } else { (1000.0, 0.6) };
        for i in 0..click_len {
            if let Some(s) = out.get_mut(start + i) {
                let x = i as f64 / f64::from(rate);
                *s = (amp * (-x * 120.0).exp() * (std::f64::consts::TAU * freq * x).sin()) as f32;
            }
        }
        k += 1;
        t = f64::from(k) * period;
    }
    out
}

/// Mono 16-bit PCM WAV bytes.
pub fn wav_bytes(samples: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_files_parse() {
        let aud = "1.000000\t1.000000\tintro\n2.500000\t3.000000\tdrop\n\\ 100 200\n";
        let m = parse_markers(aud, "labels.txt").unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!((m[1].time, m[1].label.as_str()), (2.5, "drop"));
        let csv = "time,label,kind\n00:01.5,a,beat\n3;b;bar\n";
        let m = parse_markers(csv, "m.csv").unwrap();
        assert_eq!(m.iter().map(|x| x.time).collect::<Vec<_>>(), vec![1.5, 3.0]);
        assert_eq!(m[0].kind, "beat");
        let json = r#"{"markers":[{"time":2,"label":"x"},{"time":0.5}]}"#;
        let m = parse_markers(json, "m.json").unwrap();
        assert_eq!(m[0].time, 0.5);
        assert_eq!(parse_markers("[1, 0.25]", "a.json").unwrap()[0].time, 0.25);
        assert_eq!(parse_time("1:02:03.5"), Some(3723.5));
        assert!(parse_markers("x\nnot a time", "a.csv").is_err());
        let back = parse_markers(&markers_csv(&m), "b.csv").unwrap();
        assert_eq!(back, m);
    }

    #[test]
    fn snapping_picks_the_nearest_marker_in_range() {
        let marks = [1.0, 2.0, 2.4, 5.0];
        assert_eq!(snap(2.15, &marks, 0.25), Some(2.0));
        assert_eq!(snap(2.3, &marks, 0.25), Some(2.4));
        assert_eq!(snap(3.5, &marks, 0.25), None);
        let track = MusicTrack { offset: 1.0, markers: vec![Marker { time: 3.0, ..Marker::default() }], ..MusicTrack::default() };
        assert_eq!(track.marker_times(), vec![2.0]);
    }

    #[test]
    fn beat_detector_finds_a_click_track() {
        let rate = 44100;
        let clicks = click_track(120.0, 8.0, rate, 4);
        let onsets = detect_onsets(&clicks, rate, 1.5, 0.2);
        // 16 clicks at 0, 0.5, 1.0 ... 7.5 s.
        assert!((15..=16).contains(&onsets.len()), "{} onsets: {onsets:?}", onsets.len());
        for o in &onsets {
            let nearest = (o / 0.5).round() * 0.5;
            assert!((o - nearest).abs() < 0.03, "onset {o} is not on a beat");
        }
        assert!(detect_onsets(&vec![0.0; 44100], rate, 1.5, 0.2).is_empty(), "silence has no beats");
        // Clicks over a sustained chord (its notes beat against each other): still only the clicks.
        let mut mix = click_track(120.0, 8.0, rate, 4);
        for (i, s) in mix.iter_mut().enumerate() {
            let t = i as f64 / f64::from(rate);
            let pad: f64 = [110.0, 130.81, 164.81].iter().map(|f| (std::f64::consts::TAU * f * t).sin() * 0.07).sum();
            *s += pad as f32;
        }
        let onsets = detect_onsets(&mix, rate, 1.5, 0.2);
        assert!((14..=16).contains(&onsets.len()), "{} onsets over a pad: {onsets:?}", onsets.len());
        assert!(onsets.iter().all(|o| (o - (o / 0.5).round() * 0.5).abs() < 0.03), "{onsets:?}");
    }

    #[test]
    fn peaks_cache_round_trip_and_invalidation() {
        let dir = std::env::temp_dir().join(format!("hp-cine-peaks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let audio = dir.join("t.wav");
        let s = click_track(60.0, 3.0, 8000, 0);
        std::fs::write(&audio, wav_bytes(&s, 8000)).unwrap();
        assert!(PeaksCache::load_valid(&audio).is_none());
        let c = PeaksCache::build(&audio, &s, 8000, 100);
        assert_eq!(c.peaks.len(), 300);
        assert!(c.peaks[0].1 > 0.3, "the click at 0 s is loud");
        assert!(c.peaks[50].1.abs() < 1e-6, "silence between clicks");
        c.save(&audio).unwrap();
        assert_eq!(PeaksCache::load_valid(&audio), Some(c.clone()));
        let r = c.range(0.0, 3.0, 3);
        assert_eq!(r.len(), 3);
        assert!(r.iter().all(|p| p.1 > 0.3));
        // Changing the audio invalidates the cache.
        std::fs::write(&audio, wav_bytes(&s[..8000], 8000)).unwrap();
        assert!(PeaksCache::load_valid(&audio).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
