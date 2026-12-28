//! CSEET: from the map to the physics simulation.
//!
//! - [`build`]: collision and bodies made from brushes, displacements, props and ragdolls. The physics tool and the
//!   playing scene share it.
//! - [`live`]: the physics of a scene that is playing (F6), started by the first input that needs it.

#![forbid(unsafe_code)]

pub mod build;
pub mod live;

pub use build::Ragdoll;
pub use live::{Death, LivePhysics, Map, Report};
