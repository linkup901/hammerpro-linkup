//! Non-destructive model deforms for CSEET's Deform mode.
//!
//! * [`params`]: the deform block stored on a prop (`cseet_deform` keyvalue), its hash and GPU packing.
//! * [`math`]: the deform function f(p) and its Jacobian (normals use the inverse-transpose).
//!   The same math is written in WGSL in `deform.wgsl` ([`WGSL`]); hp-render tests compare both.
//! * [`cuts`]: how many cut planes a bend or twist needs (angle tolerance + sagitta check), snapped
//!   to the model's own vertex rings, optional cross-section cuts for twists, with a triangle budget.
//! * [`slice`]: crack-free planar slicing of an indexed triangle mesh (cuts computed once per
//!   position edge, attributes lerped per corner, slivers snapped away).
//! * [`collision`]: convex pieces clipped per segment between cut planes (re-hulled by the caller).
//!
//! The math is written from the textbook definitions (arc bend with straight carry-over beyond the
//! limits, linear twist with rigid carry-over, linear taper, per-axis scale); no code was copied from
//! GPL tools.

pub mod collision;
pub mod cuts;
pub mod math;
pub mod params;
pub mod slice;

pub use cuts::{CutPlan, plan_cuts};
pub use params::{Axis, DeformParams};

/// The WGSL twin of [`math`] (functions only, no bindings): `deform_apply(d0, d1, d2, d3, p, n, t)`.
pub const WGSL: &str = include_str!("deform.wgsl");

/// Source SDK 2013 limits (public/studio.h, public/optimize.h of the SDK 2013 SP tree).
pub mod limits {
    /// MAXSTUDIOTRIANGLES (PC build).
    pub const MAX_STUDIO_TRIANGLES: usize = 65_536;
    /// MAXSTUDIOVERTS (PC build); VTX indices are 16-bit.
    pub const MAX_STUDIO_VERTS: usize = 65_536;
    /// MAX_NUM_BONES_PER_STRIP (optimize.h).
    pub const MAX_BONES_PER_STRIP: usize = 512;
    /// MAX_NUM_BONES_PER_VERT (studio.h).
    pub const MAX_BONES_PER_VERT: usize = 3;
    /// MAXSTUDIOSKINS: textures per model.
    pub const MAX_STUDIO_SKINS: usize = 32;
    /// MAXSTUDIOBONES.
    pub const MAX_STUDIO_BONES: usize = 128;
    /// Default soft triangle budget of a deformed prop (raised to twice the original when larger).
    pub const DEFAULT_BUDGET: usize = 10_000;
    /// Default `$maxconvexpieces` of studiomdl.
    pub const DEFAULT_MAX_CONVEX_PIECES: usize = 20;
}

/// What the editor preview of one deformed prop shows (UI and MCP reports).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreviewInfo {
    pub params: Option<DeformParams>,
    /// Triangles of the original model and of the sliced preview.
    pub triangles_before: usize,
    pub triangles_after: usize,
    /// Estimate made before slicing, and the budget it was checked against.
    pub estimate: usize,
    pub budget: usize,
    pub over_budget: bool,
    pub segments: usize,
    pub planes: usize,
    pub reused_loops: usize,
    /// Degrees per segment actually used (the larger of bend and twist over the segment count).
    pub effective_tolerance: f64,
    /// Tolerance asked for (degrees per segment); smaller than `effective_tolerance` when over budget.
    pub tolerance: f64,
    /// Cross-section cut planes (twist with cross cuts).
    pub cross_planes: usize,
    /// Why the cut count is what it is: angle, sagitta, budget or none.
    pub reason: String,
    /// Deformed local bounds.
    pub bounds: Option<([f64; 3], [f64; 3])>,
}
