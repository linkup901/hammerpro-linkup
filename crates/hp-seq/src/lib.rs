//! CSEET Sequence Preview: the pure logic of scripted scenes, with no UI and no file access.
//!
//! - [`actor`]: what an NPC or prop looks like at one moment, and the services the logic asks for.
//! - [`ain`]: the node graph files (`maps/graphs/*.ain`) of the game and routes over them.
//! - [`sight`]: when an NPC of SDK 2013 sees the player.
//! - [`script`]: `scripted_sequence` and friends as a state machine stepped by the I/O simulation.

pub mod actor;
pub mod ain;
pub mod script;
pub mod sight;
