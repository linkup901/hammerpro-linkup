//! Engine hunk budget for the 32-bit Source SDK 2013 Singleplayer engine (CSEET).
//!
//! The SP engine copies a fixed set of BSP lumps into its hunk when a map loads, plus one lighting
//! lump (the HDR one when present). Too much data gives "Engine hunk overflow!" at Spawn Server,
//! whatever the per-lump limits say. The budget was calibrated on a large real map
//! (Black Stasis 2's power station): it loaded at 26.7 MB of these lumps and crashed at 28.6 MB, so the limit is taken as the
//! middle, 27.7 MB (decimal megabytes), with about 1 MB of uncertainty either way.
//!
//! Same lump list and formula as BS2's `tools\luxel\lux_hunk.py`, so both tools agree.

/// Lumps the SP engine loads into the hunk, besides the lighting.
pub const HUNK_LUMPS: [usize; 30] = [
    0, 1, 2, 3, 4, 5, 6, 7, 10, 12, 13, 14, 16, 17, 18, 19, 20, 21, 26, 30, 31, 33, 34, 36, 37, 38, 39, 44, 45, 48,
];

pub const LUMP_LIGHTING: usize = 8;
pub const LUMP_LIGHTING_HDR: usize = 53;

/// Calibrated hunk limit in bytes (power station: loads at 26.7 MB, crashes at 28.6 MB).
pub const HUNK_LIMIT_BYTES: u64 = 27_700_000;
/// Uncertainty of the calibration, in bytes.
pub const HUNK_LIMIT_SLACK: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HunkUse {
    /// Bytes of the hunk lumps without the lighting.
    pub other: u64,
    /// Bytes of the one lighting lump the engine loads (HDR when the map has it).
    pub lighting: u64,
}

impl HunkUse {
    pub fn total(&self) -> u64 {
        self.other + self.lighting
    }

    pub fn fraction(&self) -> f64 {
        self.total() as f64 / HUNK_LIMIT_BYTES as f64
    }

    /// Bytes still free before the limit (0 when over).
    pub fn headroom(&self) -> u64 {
        HUNK_LIMIT_BYTES.saturating_sub(self.total())
    }
}

/// Hunk use from the lump lengths of a BSP header (`lengths[i]` = length of lump `i`).
pub fn hunk_use(lengths: &[u64; 64]) -> HunkUse {
    let other = HUNK_LUMPS.iter().map(|&i| lengths[i]).sum();
    let hdr = lengths[LUMP_LIGHTING_HDR];
    let lighting = if hdr > 0 { hdr } else { lengths[LUMP_LIGHTING] };
    HunkUse { other, lighting }
}

/// Hunk use read straight from the first 1036 bytes of a BSP file (VBSP header, version 19-21).
pub fn hunk_use_from_header(bytes: &[u8]) -> Option<HunkUse> {
    if bytes.len() < 8 + 64 * 16 || &bytes[0..4] != b"VBSP" {
        return None;
    }
    let version = i32::from_le_bytes(bytes[4..8].try_into().ok()?);
    let mut lengths = [0u64; 64];
    for (i, len) in lengths.iter_mut().enumerate() {
        let at = 8 + i * 16;
        // Version 21 (L4D2 and later) stores version, offset, length; earlier versions offset, length.
        let field = if version >= 21 { at + 8 } else { at + 4 };
        let v = i32::from_le_bytes(bytes[field..field + 4].try_into().ok()?);
        *len = v.max(0) as u64;
    }
    Some(hunk_use(&lengths))
}

/// Hunk use of a BSP file on disk.
pub fn hunk_use_of_file(path: &std::path::Path) -> Option<HunkUse> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = vec![0u8; 8 + 64 * 16];
    f.read_exact(&mut h).ok()?;
    hunk_use_from_header(&h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdr_lighting_wins_over_ldr() {
        let mut l = [0u64; 64];
        l[LUMP_LIGHTING] = 5;
        l[LUMP_LIGHTING_HDR] = 7;
        l[1] = 100;
        let u = hunk_use(&l);
        assert_eq!((u.other, u.lighting, u.total()), (100, 7, 107));
    }

    #[test]
    fn ldr_used_without_hdr() {
        let mut l = [0u64; 64];
        l[LUMP_LIGHTING] = 9;
        assert_eq!(hunk_use(&l).lighting, 9);
    }

    #[test]
    fn non_hunk_lumps_ignored() {
        let mut l = [0u64; 64];
        l[40] = 1_000_000_000; // pakfile
        l[35] = 1_000; // game lump
        assert_eq!(hunk_use(&l).total(), 0);
    }

    #[test]
    fn power_station_calibration_points() {
        // Crashed at 16.10 MB lighting, loaded at 14.12 MB, with the same other lumps (~12.6 MB).
        let other = 12_580_000;
        let ok = HunkUse { other, lighting: 14_124_996 };
        let crash = HunkUse { other, lighting: 16_097_300 };
        assert!(ok.total() < HUNK_LIMIT_BYTES);
        assert!(crash.total() > HUNK_LIMIT_BYTES);
    }

    #[test]
    fn header_parse() {
        let mut h = vec![0u8; 8 + 64 * 16];
        h[0..4].copy_from_slice(b"VBSP");
        h[4..8].copy_from_slice(&20i32.to_le_bytes());
        let set = |h: &mut Vec<u8>, lump: usize, len: i32| {
            let at = 8 + lump * 16 + 4;
            h[at..at + 4].copy_from_slice(&len.to_le_bytes());
        };
        set(&mut h, 7, 1000);
        set(&mut h, LUMP_LIGHTING_HDR, 500);
        set(&mut h, 40, 99_999);
        let u = hunk_use_from_header(&h).unwrap();
        assert_eq!((u.other, u.lighting), (1000, 500));
        assert!(hunk_use_from_header(b"nope").is_none());
    }

    /// Prints the hunk use of the BSP named by HUNK_BSP (run with --ignored --nocapture).
    #[test]
    #[ignore]
    fn real_bsp_from_env() {
        let Ok(p) = std::env::var("HUNK_BSP") else { return };
        let u = hunk_use_of_file(std::path::Path::new(&p)).expect("bsp");
        println!("HUNK {p}: other {} lighting {} total {} ({:.1}%)", u.other, u.lighting, u.total(), u.fraction() * 100.0);
    }
}
