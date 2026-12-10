//! CSEET: Smart Seamless (port of the Map Audit Tool's "smart seamless" sewing 2 and tiling tools).
//!
//! Sewing surveys every displacement join the way vbsp decides neighbours (base corners only, 0.01 units),
//! finds the joins that are meant to meet but that vbsp will not link (offset bases, uneven T-junctions,
//! partial rows, near misses, open cracks), and resolves them: base-corner snap, re-patch (N into M on
//! straight strips, lossless quadrant splits), fillers for holes, then the plain / distributed / T-stitch /
//! hold sew. Everything is planned on a copy, re-parsed and checked after each stage, and applied as one
//! undo step. Tiling (stock shaders only) lives in [`tiling`].

pub mod model;
pub mod sew;
pub mod snap;
pub mod structure;
pub mod tiling;
mod pipeline;
#[cfg(test)]
mod tests;

use crate::Id;

pub use model::{JoinClass, Patch, Survey};
pub use pipeline::{FlaggedJoin, Resolver, SewReport, SurveyReport, Work};

/// Default visgroup of what Smart Seamless changes.
pub const SEAMLESS_VISGROUP: &str = "Smart Seamless";
/// Undo label of the sewing.
pub const SMART_SEW_LABEL: &str = "Smart sew";

/// Every threshold of the survey and the resolvers (the reference values of the Map Audit Tool).
#[derive(Clone, Debug, PartialEq)]
pub struct SewConfig {
    /// A base edge missing by more than 0.01 but less than this is a near miss.
    pub snap: f64,
    /// Displaced edges closer than this everywhere count as sewn.
    pub sewn: f64,
    pub near_frac: f64,
    pub near_max: f64,
    pub min_overlap: f64,
    pub rot_deg: f64,
    /// (warn, bad) limits of the plain-sew prediction.
    pub move_limits: (f64, f64),
    pub crease: (f64, f64),
    pub crease_gain: (f64, f64),
    pub spike: (f64, f64),
    pub stretch: (f64, f64),
    pub stretch_gain: (f64, f64),
    pub aspect: (f64, f64),
    pub texstretch: (f64, f64),
    pub slope_gain: (f64, f64),
    pub alpha: (f64, f64),
    pub walk_nz: f64,
    /// Most rows the distributed sew moves inward (2..6).
    pub band_max: usize,
    pub row_move: f64,
    pub sweeps: usize,
    pub target_spacing: Option<f64>,
    pub max_power: u32,
    /// Solid ids that never move (hold).
    pub hold: Vec<Id>,
    /// Only joins touching these solid ids are resolved.
    pub only: Option<Vec<Id>>,
    pub do_snap: bool,
    pub do_repatch: bool,
    pub do_filler: bool,
    pub do_sew: bool,
    pub partial_fix: bool,
    /// An edge mismatch of more than this many cells is a ledge: flagged, never sewn.
    pub ledge: f64,
    pub snap_lat: f64,
    pub snap_step: f64,
    pub snap_gap_cells: f64,
    pub snap_resid: f64,
    pub snap_pick_axial: bool,
    pub snap_slant: f64,
    pub snap_flat_first: bool,
    pub snap_thick: f64,
    /// Re-base a whole field onto its neighbour's plane at a terraced seam (Map Audit Tool "millgaps"; off by
    /// default: it moves bases a long way and does worse on fields the corner snap links).
    pub snap_rebase: bool,
    /// Also find seams whose bases are stacked far apart when the displaced surfaces meet ("millgaps").
    pub terrace_survey: bool,
    /// Largest base move (units along the base normal) the snap makes without asking.
    pub max_base_move: f64,
    /// The user agreed to larger base moves.
    pub allow_large_base_moves: bool,
    /// Visgroup for what changed (None: no visgroup).
    pub visgroup: Option<String>,
}

impl Default for SewConfig {
    fn default() -> Self {
        Self {
            snap: 1.0,
            sewn: 0.02,
            near_frac: 1.0,
            near_max: 96.0,
            min_overlap: 2.0,
            rot_deg: 0.5,
            move_limits: (0.25, 0.5),
            crease: (20.0, 35.0),
            crease_gain: (6.0, 12.0),
            spike: (0.35, 0.6),
            stretch: (1.75, 2.75),
            stretch_gain: (1.15, 1.4),
            aspect: (4.0, 8.0),
            texstretch: (2.0, 3.0),
            slope_gain: (8.0, 14.0),
            alpha: (16.0, 64.0),
            walk_nz: 0.7,
            band_max: 6,
            row_move: 0.25,
            sweeps: 400,
            target_spacing: None,
            max_power: 4,
            hold: Vec::new(),
            only: None,
            do_snap: true,
            do_repatch: true,
            do_filler: true,
            do_sew: true,
            partial_fix: false,
            ledge: 6.0,
            snap_lat: 8.0,
            snap_step: 2048.0,
            snap_gap_cells: 2.0,
            snap_resid: 2e-4,
            snap_pick_axial: true,
            snap_slant: 1e-6,
            snap_flat_first: true,
            snap_thick: 16.0,
            snap_rebase: false,
            terrace_survey: false,
            max_base_move: 64.0,
            allow_large_base_moves: false,
            visgroup: Some(SEAMLESS_VISGROUP.to_owned()),
        }
    }
}
