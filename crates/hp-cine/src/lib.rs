//! CSEET Cinematic Mode core (stages 1-4): everything that does not need the GPU or the UI.
//!
//! - [`pose`]: camera orientation as quaternions, yaw/pitch/roll in the editor's convention (pitch up is
//!   positive, yaw 0 looks down +X, like `Camera3d`), look-at rotations, quaternion log/exp, slerp and squad.
//! - [`path`]: shots made of keyframes, the interpolation kinds (linear, centripetal Catmull-Rom, Bezier, orbit,
//!   dolly, crane, locked, handheld), arc-length reparameterisation with ease in/out, independent look targets.
//! - [`noise`]: seeded deterministic noise for the handheld camera.
//! - [`clock`]: the cinematic clock (frame-exact time, separate from wall time).
//! - [`project`]: the `*.cine.json` project file (never stored in the VMF).
//! - [`manifest`]: one JSON manifest per rendered take.
//! - [`policy`]: the clean-capture rules (what a cinematic frame hides and keeps).
//! - [`queue`]: the asynchronous render queue (jobs, progress, cancel, resume).

pub mod clock;
pub mod manifest;
pub mod noise;
pub mod path;
pub mod policy;
pub mod pose;
pub mod project;
pub mod queue;

pub use clock::CinematicClock;
pub use path::{Aspect, Ease, Handheld, Interp, Keyframe, Lens, LookKey, Orbit, RotInterp, Shot, Timing};
pub use pose::Pose;
pub use project::{CineProject, RenderSettings};

/// Format version of project files and manifests.
pub const FORMAT_VERSION: u32 = 1;
