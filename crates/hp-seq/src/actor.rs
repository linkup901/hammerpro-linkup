//! The shared vocabulary of the Sequence Preview. Change it only with the other tasks in mind: the viewports draw
//! [`ActorPose`]s, the I/O simulation produces them.

use glam::{DMat4, DVec3};

/// One entity as the running scene shows it, instead of as the map has it.
#[derive(Clone, Debug, PartialEq)]
pub struct ActorPose {
    /// Entity id in the map. Spawned copies of a template use the id of the template's entity.
    pub entity: u32,
    pub origin: DVec3,
    /// Pitch, yaw, roll in degrees.
    pub angles: DVec3,
    /// Sequence to show; None keeps the entity's own idle.
    pub sequence: Option<String>,
    /// Position in the sequence, 0 to 1. The simulation owns the time, not the renderer.
    pub cycle: f32,
    /// False while the entity does not exist (a template before it spawns, a killed entity).
    pub visible: bool,
}

/// What the logic needs to know about one sequence of a model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipInfo {
    pub seconds: f32,
    pub looping: bool,
    /// Root movement from the start of the sequence: (cycle, position, yaw), in model space. Empty: in place.
    pub movement: Vec<(f32, DVec3, f64)>,
}

/// How an NPC gets around: the sequence it shows and how fast that carries it (units per second).
#[derive(Clone, Debug, PartialEq)]
pub struct Gait {
    pub sequence: String,
    pub speed: f64,
}

/// Animation facts, answered by the content system (hp-assets).
pub trait AnimSource {
    fn clip(&self, model: &str, sequence: &str) -> Option<ClipInfo>;
    /// The walk (or run) an NPC with this model uses.
    fn gait(&self, model: &str, run: bool) -> Option<Gait>;
    /// The model's default idle sequence.
    fn idle(&self, model: &str) -> Option<String>;
    /// An attachment in model space at a moment of a sequence.
    fn attachment(&self, model: &str, sequence: &str, cycle: f32, name: &str) -> Option<DMat4>;
}

/// What stopped a line of sight.
#[derive(Clone, Debug, PartialEq)]
pub struct Blocker {
    pub point: DVec3,
    /// Solid or entity id, when known.
    pub object: Option<u32>,
}

/// The map as the logic sees it, answered by the editor.
pub trait SceneWorld {
    /// The first thing between two points that blocks sight, or None when the line is clear.
    fn blocks_sight(&self, from: DVec3, to: DVec3) -> Option<Blocker>;
    /// The height of the ground under a point, at most `down` below it.
    fn ground(&self, at: DVec3, down: f64) -> Option<f64>;
}

/// A way from one point to another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Route {
    /// From the start to the goal, both included.
    pub points: Vec<DVec3>,
    /// True when it follows the node graph of the game; false for a straight line used for lack of one.
    pub from_graph: bool,
}
