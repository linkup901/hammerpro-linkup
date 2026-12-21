//! Seeded, deterministic 1D noise for the handheld camera: the same seed, channel and time always give the
//! same value, on every machine (integer hashing, no global state, no wall clock).

fn hash(seed: u64, channel: u64, i: i64) -> u64 {
    let mut x = seed ^ channel.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (i as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    x ^= x >> 33;
    x
}

/// Lattice value in [-1, 1].
fn lattice(seed: u64, channel: u64, i: i64) -> f64 {
    (hash(seed, channel, i) >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
}

/// Smooth value noise in about [-1, 1] at `x` (lattice spacing 1), quintic fade.
pub fn value(seed: u64, channel: u64, x: f64) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    let i = x.floor();
    let f = x - i;
    let i = i as i64;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let a = lattice(seed, channel, i);
    let b = lattice(seed, channel, i + 1);
    a + (b - a) * u
}

/// Three octaves of value noise, about [-1, 1].
pub fn fbm(seed: u64, channel: u64, x: f64) -> f64 {
    let mut sum = 0.0;
    let mut amp = 1.0;
    let mut freq = 1.0;
    let mut norm = 0.0;
    for o in 0..3u64 {
        sum += amp * value(seed, channel * 8 + o, x * freq);
        norm += amp;
        amp *= 0.5;
        freq *= 2.03;
    }
    sum / norm
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_bounded() {
        for i in 0..1000 {
            let x = i as f64 * 0.037;
            let a = fbm(42, 3, x);
            assert_eq!(a.to_bits(), fbm(42, 3, x).to_bits());
            assert!((-1.0..=1.0).contains(&a));
        }
        assert_ne!(fbm(1, 0, 0.5).to_bits(), fbm(2, 0, 0.5).to_bits());
    }

    #[test]
    fn continuous() {
        let mut last = fbm(7, 1, 0.0);
        for i in 1..2000 {
            let v = fbm(7, 1, i as f64 * 0.001);
            assert!((v - last).abs() < 0.05);
            last = v;
        }
    }
}
