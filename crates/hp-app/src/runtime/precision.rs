//! CSEET Precision Placement: what the panel and its preview share.

use glam::DVec3;

/// The state of the Precision Placement panel.
#[derive(Clone, Debug)]
pub struct PrecisionRuntime {
    pub open: bool,
    /// Distance of Offset.
    pub offset: f64,
    /// Depth of Embed.
    pub embed: f64,
    /// Farthest surface the commands and Extend to meet look for.
    pub max: f64,
    /// Most degrees Balance and Best seat may tilt.
    pub max_tilt: f64,
    /// Flush may turn the object when the faces are not parallel.
    pub rotate: bool,
    /// Handle several selected objects as one rigid object.
    pub together: bool,
    /// Extend to meet: both ends, keep the end square, cut back ends that go in.
    pub both_ends: bool,
    pub square_end: bool,
    pub trim: bool,
    /// The preview of the command under the mouse.
    pub ghost: Option<PrecisionGhost>,
}

impl Default for PrecisionRuntime {
    fn default() -> Self {
        Self {
            open: false,
            offset: 1.0,
            embed: 1.0,
            max: 1024.0,
            max_tilt: 45.0,
            rotate: false,
            together: false,
            both_ends: false,
            square_end: false,
            trim: false,
            ghost: None,
        }
    }
}

/// Lines drawn in the views where a command would put the objects.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrecisionGhost {
    pub lines: Vec<[DVec3; 2]>,
    /// False when the result still overlaps something.
    pub clear: bool,
}
