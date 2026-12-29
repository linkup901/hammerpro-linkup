//! CSEET Sequence Preview: what the editor views show while a scripted scene is designed, without the player view.

use std::sync::Arc;

use hp_vmf::Id;

use super::{SceneReport, SceneRing};
use crate::state::ProjectorOverride;

/// A stand-in for the player that is put on the floor to see who notices him there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TestPlayer {
    pub feet: glam::DVec3,
    pub yaw: f64,
    pub crouched: bool,
}

/// A distance of an `ai_script_conditions` that was changed while the scene ran in the player view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangeTune {
    pub entity: Id,
    pub key: &'static str,
    /// As the keyvalue has it: negative for "farther than".
    pub value: f64,
    pub before: f64,
}

/// One answer for the test player: a condition that would fire here or not, and why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    pub entity: Id,
    pub passed: bool,
    pub text: String,
}

/// Where the player was in the last player view, ten times a second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WalkPoint {
    pub at: f64,
    pub feet: glam::DVec3,
    pub yaw: f64,
    pub crouched: bool,
}

/// A door, a train or what they carry, away from its place in the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneMove {
    pub entity: Id,
    /// Its middle in the map.
    pub center: glam::DVec3,
    pub matrix: glam::DMat4,
}

/// One moment of a simulated scene, shown in the editor views.
#[derive(Clone, Debug, Default)]
pub struct SceneFrame {
    pub time: f64,
    pub poses: Vec<hp_seq::actor::ActorPose>,
    pub lights: Vec<ProjectorOverride>,
    pub moved: Vec<SceneMove>,
    pub player: glam::DVec3,
    pub report: Arc<SceneReport>,
}

#[derive(Clone, Debug, Default)]
pub struct SceneDesign {
    pub player: Option<TestPlayer>,
    /// Rings and view cones of the selected conditions and NPCs.
    pub report: Arc<SceneReport>,
    pub verdicts: Vec<Verdict>,
    /// The handle under the pointer or in the hand.
    pub hot: Option<RangeHandle>,
    /// Distances changed in the player view, and whether they go into the map when it is left.
    pub tuned: Vec<RangeTune>,
    pub keep: bool,
    /// The moment of the Scene timeline, when it shows one.
    pub frame: Option<SceneFrame>,
    /// The posed actor of the selected script: where, and what it shows.
    pub ghost: Option<(glam::DVec3, String)>,
    pub timeline_open: bool,
    /// Points; 0 is the usual height.
    pub timeline_height: f32,
    pub walk: Vec<WalkPoint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeHandle {
    Ring { entity: Id, key: &'static str },
    Player,
    PlayerTurn,
}

impl RangeHandle {
    pub fn of(ring: &SceneRing) -> RangeHandle {
        RangeHandle::Ring { entity: ring.entity, key: ring.key }
    }
}
