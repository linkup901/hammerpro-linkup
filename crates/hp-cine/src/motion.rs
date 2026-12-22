//! Motion blur (stage 8): a shutter angle on the cinematic clock. Each output frame is the average of
//! `samples` sub-frames spread evenly over the open shutter (`shutter_angle / 360` of the frame interval,
//! centred on the frame time). Sub-frame times come from the frame number only, so blur is deterministic.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionBlur {
    pub enabled: bool,
    /// Degrees (180 is the film standard; 360 is a fully open shutter).
    pub shutter_angle: f64,
    /// Sub-frames rendered and averaged per frame.
    pub samples: u32,
}

impl Default for MotionBlur {
    fn default() -> Self {
        Self { enabled: true, shutter_angle: 180.0, samples: 8 }
    }
}

impl MotionBlur {
    /// Sub-frame times (seconds) for the frame at `t`, `fps` frames per second. One sample (or blur off): `[t]`.
    pub fn subframe_times(&self, t: f64, fps: u32) -> Vec<f64> {
        let n = self.samples.clamp(1, 64) as usize;
        if !self.enabled || n == 1 {
            return vec![t];
        }
        let open = (self.shutter_angle.clamp(0.0, 360.0) / 360.0) / f64::from(fps.max(1));
        (0..n).map(|i| t + open * ((i as f64 + 0.5) / n as f64 - 0.5)).collect()
    }
}

/// Averages equally sized RGBA8 frames (integer sums, round half up): the same inputs always give the same bytes.
pub fn accumulate(frames: &[Vec<u8>]) -> Vec<u8> {
    let Some(first) = frames.first() else { return Vec::new() };
    let n = frames.len() as u32;
    let mut sum = vec![0u32; first.len()];
    for f in frames {
        for (s, v) in sum.iter_mut().zip(f.iter()) {
            *s += u32::from(*v);
        }
    }
    sum.into_iter().map(|s| ((s + n / 2) / n).min(255) as u8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutter_times_are_centred_and_deterministic() {
        let mb = MotionBlur { enabled: true, shutter_angle: 180.0, samples: 4 };
        let t = mb.subframe_times(1.0, 24);
        assert_eq!(t.len(), 4);
        let open = 0.5 / 24.0;
        assert!((t[0] - (1.0 - open * 0.375)).abs() < 1e-12);
        assert!((t.iter().sum::<f64>() / 4.0 - 1.0).abs() < 1e-12, "centred on the frame time");
        assert!((t[3] - t[0] - open * 0.75).abs() < 1e-12);
        assert_eq!(mb.subframe_times(1.0, 24), t, "same frame, same sub-frames");
        assert_eq!(MotionBlur { enabled: false, ..mb.clone() }.subframe_times(2.0, 24), vec![2.0]);
        // 360 degrees covers the whole frame interval.
        let full = MotionBlur { shutter_angle: 360.0, samples: 2, ..mb }.subframe_times(0.0, 10);
        assert!((full[1] - full[0] - 0.05).abs() < 1e-12);
    }

    #[test]
    fn accumulation_is_exact_and_repeatable() {
        let a = vec![0u8, 10, 255, 255];
        let b = vec![255u8, 11, 255, 255];
        let m = accumulate(&[a.clone(), b.clone()]);
        assert_eq!(m, vec![128, 11, 255, 255]);
        assert_eq!(accumulate(&[a.clone(), b.clone()]), m);
        assert_eq!(accumulate(&[a.clone()]), a);
    }
}