//! Environment on the cinematic clock (stage 8): wind (sway strength, speed and direction), water animation
//! speed and fog (density and colour) keyed over a shot's time.
//!
//! Speeds are integrated over time (piecewise linear speed, exact trapezoids), so changing the wind or water
//! speed between keys never makes grass or water jump: the animation time is continuous. Values between keys
//! are interpolated linearly; before the first key and after the last the nearest key holds. A value no key
//! sets keeps the map's own (wind strength 1, speed 1, the map's fog).

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvKey {
    /// Seconds from the start of the shot.
    pub time: f64,
    /// Sway strength multiplier (1: as authored).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wind_strength: Option<f64>,
    /// Sway speed multiplier (1: as authored).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wind_speed: Option<f64>,
    /// Wind direction (yaw, degrees): sprites sway and lean along it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wind_dir: Option<f64>,
    /// Water animation speed multiplier (1: as authored).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub water_speed: Option<f64>,
    /// Fog density multiplier of the map's fog (max density and distance).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fog_density: Option<f64>,
    /// Fog colour, 0 to 255.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fog_color: Option<[f64; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvTrack {
    pub keys: Vec<EnvKey>,
}

/// The environment at one instant of a shot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnvSample {
    /// Sway animation time (seconds of sway).
    pub wind_time: f64,
    pub wind_strength: f64,
    pub wind_dir: Option<f64>,
    /// Water animation time.
    pub water_time: f64,
    pub fog_density: Option<f64>,
    pub fog_color: Option<[f64; 3]>,
}

impl EnvTrack {
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn sort(&mut self) {
        self.keys.retain(|k| k.time.is_finite());
        self.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    fn keyed(&self, get: impl Fn(&EnvKey) -> Option<f64>) -> Vec<(f64, f64)> {
        let mut v: Vec<(f64, f64)> =
            self.keys.iter().filter_map(|k| get(k).filter(|x| x.is_finite()).map(|x| (k.time, x))).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    }

    /// The environment at `t` seconds. `scene_time` is the clock time animated content would use without keys.
    pub fn sample(&self, t: f64, scene_time: f64) -> EnvSample {
        let ws = self.keyed(|k| k.wind_speed);
        let wa = self.keyed(|k| k.water_speed);
        let offset = scene_time - t;
        EnvSample {
            wind_time: offset + integral(&ws, t),
            wind_strength: value(&self.keyed(|k| k.wind_strength), t).unwrap_or(1.0).clamp(0.0, 16.0),
            wind_dir: value(&self.keyed(|k| k.wind_dir), t),
            water_time: offset + integral(&wa, t),
            fog_density: value(&self.keyed(|k| k.fog_density), t).map(|d| d.clamp(0.0, 16.0)),
            fog_color: {
                let r = self.keyed(|k| k.fog_color.map(|c| c[0]));
                let g = self.keyed(|k| k.fog_color.map(|c| c[1]));
                let b = self.keyed(|k| k.fog_color.map(|c| c[2]));
                match (value(&r, t), value(&g, t), value(&b, t)) {
                    (Some(r), Some(g), Some(b)) => Some([r, g, b].map(|c| c.clamp(0.0, 255.0))),
                    _ => None,
                }
            },
        }
    }
}

/// Linear interpolation of keyed values (None when nothing is keyed).
fn value(keys: &[(f64, f64)], t: f64) -> Option<f64> {
    let first = keys.first()?;
    let last = keys.last()?;
    if t <= first.0 {
        return Some(first.1);
    }
    if t >= last.0 {
        return Some(last.1);
    }
    let i = keys.partition_point(|k| k.0 <= t).clamp(1, keys.len() - 1) - 1;
    let (a, b) = (keys[i], keys[i + 1]);
    let u = if b.0 - a.0 > 1e-12 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
    Some(a.1 + (b.1 - a.1) * u)
}

/// Integral of the speed from 0 to `t` (speed 1 when nothing is keyed; held before the first and after the last key).
fn integral(keys: &[(f64, f64)], t: f64) -> f64 {
    if keys.is_empty() || !t.is_finite() {
        return t;
    }
    let speed = |x: f64| value(keys, x).unwrap_or(1.0);
    // Break points: 0, every key inside (0, t), t.
    let (lo, hi, sign) = if t >= 0.0 { (0.0, t, 1.0) } else { (t, 0.0, -1.0) };
    let mut pts = vec![lo];
    pts.extend(keys.iter().map(|k| k.0).filter(|x| *x > lo && *x < hi));
    pts.push(hi);
    let area: f64 = pts.windows(2).map(|w| (w[1] - w[0]) * (speed(w[0]) + speed(w[1])) * 0.5).sum();
    area * sign
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_keys_interpolate_and_integrate() {
        let empty = EnvTrack::default();
        let s = empty.sample(3.0, 3.0);
        assert_eq!((s.wind_time, s.water_time, s.wind_strength), (3.0, 3.0, 1.0));
        assert!(s.fog_density.is_none() && s.fog_color.is_none() && s.wind_dir.is_none());

        let track = EnvTrack {
            keys: vec![
                EnvKey { time: 0.0, wind_speed: Some(1.0), wind_strength: Some(0.5), fog_density: Some(1.0), fog_color: Some([0.0, 0.0, 0.0]), ..EnvKey::default() },
                EnvKey { time: 2.0, wind_speed: Some(3.0), wind_strength: Some(2.5), wind_dir: Some(90.0), water_speed: Some(0.0), fog_density: Some(3.0), fog_color: Some([200.0, 100.0, 50.0]), ..EnvKey::default() },
            ],
        };
        let s = track.sample(1.0, 1.0);
        assert!((s.wind_strength - 1.5).abs() < 1e-12);
        assert_eq!(s.fog_density, Some(2.0));
        assert_eq!(s.fog_color, Some([100.0, 50.0, 25.0]));
        assert_eq!(s.wind_dir, Some(90.0));
        // Speed ramps 1 -> 2 over the first second: area 1.5.
        assert!((s.wind_time - 1.5).abs() < 1e-12, "{}", s.wind_time);
        // Water speed is 0 from the only key: water stands still.
        assert_eq!(s.water_time, 0.0);
        // After the last key speed 3 holds: 0..2 area 4, 2..4 area 6.
        let s = track.sample(4.0, 4.0);
        assert!((s.wind_time - 10.0).abs() < 1e-12);
        // Continuous: tiny steps give tiny changes.
        let a = track.sample(1.999, 1.999).wind_time;
        let b = track.sample(2.001, 2.001).wind_time;
        assert!((b - a).abs() < 0.01);
        // A scene time offset (sequence renders) is kept.
        assert!((track.sample(1.0, 11.0).wind_time - 11.5).abs() < 1e-12);
        // Same input, same output.
        assert_eq!(track.sample(1.37, 1.37), track.sample(1.37, 1.37));
    }
}