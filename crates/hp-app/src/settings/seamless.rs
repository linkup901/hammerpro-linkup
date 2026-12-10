//! CSEET: Smart Seamless settings (sewing options, the user's variant table, overlay types, road keywords).

use serde::{Deserialize, Serialize};

use hp_editor::seamless::SewConfig;
use hp_editor::seamless::tiling::{OverlayProfile, RoadConfig, TilingConfig, VariantTable};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeamlessSettings {
    pub do_snap: bool,
    pub do_repatch: bool,
    pub do_filler: bool,
    pub do_sew: bool,
    /// Rows the distributed sew may move inward (2..6).
    pub band_max: usize,
    /// Largest base move (units) made without asking.
    pub max_base_move: f64,
    /// Put what changed in the visgroup.
    pub use_visgroup: bool,
    pub visgroup: String,
    /// The variant table: `material => variant, variant; size=WxH; band=N; mid; blend=material` per line.
    pub variant_table: String,
    /// Overlay types: `name | road or ground | materials | size=MIN-MAX | ...` per line.
    pub overlay_types: String,
    /// Words that make a material a road material, comma separated.
    pub road_keywords: String,
    pub overlay_share: f64,
    pub seed: u64,
}

impl Default for SeamlessSettings {
    fn default() -> Self {
        Self {
            do_snap: true,
            do_repatch: true,
            do_filler: true,
            do_sew: true,
            band_max: 6,
            max_base_move: 64.0,
            use_visgroup: true,
            visgroup: hp_editor::seamless::SEAMLESS_VISGROUP.to_owned(),
            variant_table: String::new(),
            overlay_types: OverlayProfile::default().types_text(),
            road_keywords: "ASPHALT, TARMAC, ROAD".to_owned(),
            overlay_share: 0.5,
            seed: 1,
        }
    }
}

impl SeamlessSettings {
    pub fn sew_config(&self) -> SewConfig {
        SewConfig {
            do_snap: self.do_snap,
            do_repatch: self.do_repatch,
            do_filler: self.do_filler,
            do_sew: self.do_sew,
            band_max: self.band_max.clamp(2, 6),
            max_base_move: self.max_base_move.max(0.0),
            visgroup: self.use_visgroup.then(|| self.visgroup.trim().to_owned()).filter(|v| !v.is_empty()),
            ..SewConfig::default()
        }
    }

    /// The tiling configuration, or the first error of the variant table or the overlay types.
    pub fn tiling_config(&self) -> Result<TilingConfig, String> {
        let variants = VariantTable::parse(&self.variant_table)?;
        let mut overlays = OverlayProfile { share: self.overlay_share.clamp(0.0, 1.0), seed: self.seed, ..OverlayProfile::default() };
        overlays.parse_types(&self.overlay_types)?;
        let keywords: Vec<String> =
            self.road_keywords.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
        Ok(TilingConfig {
            variants,
            road: RoadConfig { keywords, seed: self.seed.wrapping_add(6), ..RoadConfig::default() },
            overlays,
            seed: self.seed,
            visgroup: self.use_visgroup.then(|| self.visgroup.trim().to_owned()).filter(|v| !v.is_empty()),
            ..TilingConfig::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_build_configs_and_round_trip() {
        let s = SeamlessSettings::default();
        assert!(s.tiling_config().is_ok());
        assert_eq!(s.sew_config().max_base_move, 64.0);
        let j = serde_json::to_string(&s).unwrap();
        let back: SeamlessSettings = serde_json::from_str(&j).unwrap();
        assert_eq!(back, s);
        let bad = SeamlessSettings { variant_table: "oops".to_owned(), ..s };
        assert!(bad.tiling_config().is_err());
    }
}
