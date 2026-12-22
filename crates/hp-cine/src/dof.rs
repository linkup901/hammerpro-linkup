//! Depth of field (stage 8): thin-lens circle-of-confusion math and a deterministic CoC gather blur that runs
//! on a captured frame and its depth buffer.
//!
//! Units: map distances are Source units (1 unit = 0.75 inch = 19.05 mm). The focal length comes from the
//! shot's vertical FOV and the sensor height (24 mm, full frame, by default), so zooming changes the depth of
//! field like a real lens.

use glam::DVec3;
use serde::{Deserialize, Serialize};

/// Millimetres per Source unit (0.75 inch).
pub const MM_PER_UNIT: f64 = 19.05;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DofQuality {
    Low,
    #[default]
    Medium,
    High,
}

impl DofQuality {
    pub const ALL: [DofQuality; 3] = [DofQuality::Low, DofQuality::Medium, DofQuality::High];

    pub fn id(self) -> &'static str {
        match self {
            DofQuality::Low => "low",
            DofQuality::Medium => "medium",
            DofQuality::High => "high",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|q| q.id() == s)
    }

    /// Samples per pixel of the gather blur.
    pub fn samples(self) -> usize {
        match self {
            DofQuality::Low => 16,
            DofQuality::Medium => 32,
            DofQuality::High => 64,
        }
    }
}

/// Depth of field of a shot. Focus distance is keyed per keyframe (`Keyframe::focus`, the focus track); this is
/// the lens and the default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DofSettings {
    pub enabled: bool,
    /// Aperture as an f-number (f/2.8 by default).
    pub f_stop: f64,
    /// Focus distance in units when no keyframe sets one.
    pub focus_distance: f64,
    /// Focus on the look target (or `autofocus_point`) every frame instead of the focus track.
    pub autofocus: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autofocus_point: Option<DVec3>,
    /// Sensor height in mm (24: full frame).
    pub sensor_height_mm: f64,
    /// Largest blur radius in pixels at 1080 lines (scaled with the image height).
    pub max_blur_px: f64,
    pub quality: DofQuality,
}

impl Default for DofSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            f_stop: 2.8,
            focus_distance: 256.0,
            autofocus: false,
            autofocus_point: None,
            sensor_height_mm: 24.0,
            max_blur_px: 24.0,
            quality: DofQuality::Medium,
        }
    }
}

/// Focal length (mm) of a lens with vertical field of view `fov_deg` on a sensor `sensor_h` mm tall.
pub fn focal_length_mm(fov_deg: f64, sensor_h: f64) -> f64 {
    let half = (fov_deg.clamp(1.0, 170.0) * 0.5).to_radians();
    sensor_h.max(1.0) * 0.5 / half.tan()
}

/// Circle of confusion diameter on the sensor (mm) for an object at `depth` units when focused at `focus` units
/// (thin lens: c = A * |S2 - S1| / S2 * f / (S1 - f), A = f / N).
pub fn coc_mm(depth: f64, focus: f64, focal_mm: f64, f_stop: f64) -> f64 {
    let f = focal_mm.max(0.1);
    let s1 = (focus.max(0.01) * MM_PER_UNIT).max(f * 1.001);
    let s2 = (if depth.is_finite() { depth } else { 1e12 }).max(0.01) * MM_PER_UNIT;
    let a = f / f_stop.max(0.5);
    a * (s2 - s1).abs() / s2 * f / (s1 - f)
}

/// Circle of confusion diameter in pixels for an image `image_h` pixels tall.
pub fn coc_px(depth: f64, focus: f64, focal_mm: f64, f_stop: f64, sensor_h: f64, image_h: u32) -> f64 {
    coc_mm(depth, focus, focal_mm, f_stop) / sensor_h.max(1.0) * f64::from(image_h)
}

/// Hyperfocal distance in units (focus here and everything to infinity is acceptably sharp), for a CoC limit in mm.
pub fn hyperfocal_units(focal_mm: f64, f_stop: f64, coc_limit_mm: f64) -> f64 {
    (focal_mm * focal_mm / (f_stop.max(0.5) * coc_limit_mm.max(1e-4)) + focal_mm) / MM_PER_UNIT
}

/// Distance along the view axis from a reversed-Z depth value (1 at `near`, 0 at `far`).
pub fn linear_depth(z: f32, near: f64, far: f64) -> f64 {
    let (n, f) = (near.max(1e-3), far.max(near + 1.0));
    let a = n / (f - n);
    let b = n * f / (f - n);
    let z = f64::from(z).clamp(0.0, 1.0);
    b / (z + a)
}

/// Golden-angle disk samples (unit disk), always the same: the blur is deterministic.
fn disk(n: usize) -> Vec<(f64, f64)> {
    let ga = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    (0..n)
        .map(|i| {
            let r = ((i as f64 + 0.5) / n as f64).sqrt();
            let a = i as f64 * ga;
            (r * a.cos(), r * a.sin())
        })
        .collect()
}

/// Per-pixel blur radius (pixels) of an image from its linear depth, clamped to `max_radius`.
pub fn coc_map(depth: &[f64], focus: f64, focal_mm: f64, f_stop: f64, sensor_h: f64, image_h: u32, max_radius: f64) -> Vec<f32> {
    depth
        .iter()
        .map(|d| (coc_px(*d, focus, focal_mm, f_stop, sensor_h, image_h) * 0.5).clamp(0.0, max_radius.max(0.0)) as f32)
        .collect()
}

/// CoC gather blur of an RGBA8 image (`w x h`), radius per pixel in `radius` (pixels). Samples behind the
/// centre pixel only spread as far as the centre's own blur, so sharp foreground edges do not smear onto
/// a blurred background and blurred foreground spreads over sharp background. Deterministic (fixed pattern).
pub fn blur(rgba: &[u8], w: u32, h: u32, radius: &[f32], depth: &[f64], samples: usize) -> Vec<u8> {
    use rayon::prelude::*;
    let (wu, hu) = (w as usize, h as usize);
    if rgba.len() < wu * hu * 4 || radius.len() < wu * hu || depth.len() < wu * hu {
        return rgba.to_vec();
    }
    let pattern = disk(samples.clamp(4, 256));
    let mut out = vec![0u8; wu * hu * 4];
    out.par_chunks_mut(wu * 4).enumerate().for_each(|(y, row)| {
        for x in 0..wu {
            let i = y * wu + x;
            let rc = f64::from(radius[i]);
            let dc = depth[i];
            if rc < 0.5 && !pattern.is_empty() {
                // Still gather foreground blur that spreads over this pixel.
            }
            let mut acc = [0.0f64; 3];
            let mut wsum = 0.0f64;
            // Centre sample.
            let c = &rgba[i * 4..i * 4 + 3];
            acc[0] += f64::from(c[0]);
            acc[1] += f64::from(c[1]);
            acc[2] += f64::from(c[2]);
            wsum += 1.0;
            let search = rc.max(1.0).max(max_neighbour(radius, wu, hu, x, y));
            if search >= 0.75 {
                for (sx, sy) in &pattern {
                    let ox = (sx * search).round() as isize;
                    let oy = (sy * search).round() as isize;
                    let px = (x as isize + ox).clamp(0, wu as isize - 1) as usize;
                    let py = (y as isize + oy).clamp(0, hu as isize - 1) as usize;
                    let j = py * wu + px;
                    let dist = ((ox * ox + oy * oy) as f64).sqrt();
                    let rs = f64::from(radius[j]);
                    // Behind the centre: limited by the centre's blur. In front: by its own blur.
                    let reach = if depth[j] > dc { rs.min(rc) } else { rs };
                    let wgt = (reach - dist + 1.0).clamp(0.0, 1.0);
                    if wgt <= 0.0 {
                        continue;
                    }
                    let s = &rgba[j * 4..j * 4 + 3];
                    acc[0] += f64::from(s[0]) * wgt;
                    acc[1] += f64::from(s[1]) * wgt;
                    acc[2] += f64::from(s[2]) * wgt;
                    wsum += wgt;
                }
            }
            for k in 0..3 {
                row[x * 4 + k] = (acc[k] / wsum).round().clamp(0.0, 255.0) as u8;
            }
            row[x * 4 + 3] = rgba[i * 4 + 3];
        }
    });
    out
}

/// Largest blur radius in a small neighbourhood (foreground blur that may spread over a sharp pixel).
fn max_neighbour(radius: &[f32], w: usize, h: usize, x: usize, y: usize) -> f64 {
    let mut m = 0.0f32;
    let step = 4usize;
    for dy in [-2isize, -1, 0, 1, 2] {
        for dx in [-2isize, -1, 0, 1, 2] {
            let px = (x as isize + dx * step as isize).clamp(0, w as isize - 1) as usize;
            let py = (y as isize + dy * step as isize).clamp(0, h as isize - 1) as usize;
            m = m.max(radius[py * w + px]);
        }
    }
    f64::from(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coc_math() {
        // 50 mm on full frame is about 27 degrees vertical.
        let f = focal_length_mm(26.99, 24.0);
        assert!((f - 50.0).abs() < 0.1, "{f}");
        // In focus: zero blur. Farther or nearer: blur grows; wider aperture: more blur.
        let focus = 300.0;
        assert!(coc_mm(focus, focus, 50.0, 2.8) < 1e-9);
        let near = coc_mm(100.0, focus, 50.0, 2.8);
        let far = coc_mm(3000.0, focus, 50.0, 2.8);
        assert!(near > 0.1 && far > 0.01);
        assert!(coc_mm(3000.0, focus, 50.0, 1.4) > far * 1.9);
        // Infinity converges to A * f / (S1 - f).
        let inf = coc_mm(f64::INFINITY, focus, 50.0, 2.8);
        let s1 = focus * MM_PER_UNIT;
        assert!((inf - (50.0 / 2.8) * 50.0 / (s1 - 50.0)).abs() < 1e-6);
        // Known value: 50 mm f/2 focused at 3 m, object at infinity: c = 25*50/2950 = 0.4237 mm.
        let c = coc_mm(f64::INFINITY, 3000.0 / MM_PER_UNIT, 50.0, 2.0);
        assert!((c - 0.4237).abs() < 1e-3, "{c}");
        // Hyperfocal of 50 mm f/8 with 0.03 mm CoC is about 10.47 m.
        let hf = hyperfocal_units(50.0, 8.0, 0.03) * MM_PER_UNIT / 1000.0;
        assert!((hf - 10.47).abs() < 0.05, "{hf}");
        // Pixels scale with the image height.
        assert!((coc_px(1000.0, focus, 50.0, 2.8, 24.0, 2160) / coc_px(1000.0, focus, 50.0, 2.8, 24.0, 1080) - 2.0).abs() < 1e-9);
        // Reversed Z: 1 is near, 0 is far.
        assert!((linear_depth(1.0, 4.0, 65536.0) - 4.0).abs() < 1e-6);
        assert!((linear_depth(0.0, 4.0, 65536.0) - 65536.0).abs() < 1e-3);
    }

    #[test]
    fn blur_is_deterministic_and_keeps_focus_sharp() {
        let (w, h) = (64u32, 32u32);
        let mut img = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let v = if (x / 4 + y / 4) % 2 == 0 { 255 } else { 0 };
                img[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        // Left half in focus (depth 300), right half far away.
        let depth: Vec<f64> = (0..w * h).map(|i| if i % w < w / 2 { 300.0 } else { 5000.0 }).collect();
        let radius = coc_map(&depth, 300.0, 50.0, 1.4, 24.0, 1080, 6.0);
        assert_eq!(radius[0], 0.0);
        assert!(radius[(w - 1) as usize] > 1.0);
        let a = blur(&img, w, h, &radius, &depth, 32);
        let b = blur(&img, w, h, &radius, &depth, 32);
        assert_eq!(a, b, "same input, same output");
        // In-focus pixels away from the edge stay exactly as they were.
        let i = ((10 * w + 5) * 4) as usize;
        assert_eq!(a[i], img[i]);
        // Far pixels are blurred towards grey.
        let j = ((16 * w + 56) * 4) as usize;
        assert!(a[j] > 20 && a[j] < 235, "{}", a[j]);
    }
}