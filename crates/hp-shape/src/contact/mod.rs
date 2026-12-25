//! CSEET Precision Placement: the contact engine (exact distances, contact areas and
//! overlaps between a moving object and the surfaces around it).

mod bvh;
mod moves;
mod scene;
mod tri;
mod types;

pub use bvh::Bvh;
pub use moves::{Foot, MoveIssue, Moved, Rest, SupportPoint, tilt_degrees, turn_about};
pub use scene::{ContactScene, MovingShape, Piece, Receiver};
pub use types::{
    BuriedPart, CastHit, ContactArea, ContactLevels, ContactReport, ContactStatus, ReceiverContact, ReceiverId,
    ReceiverKind, ShapeMode, SurfacePoint,
};

#[cfg(test)]
mod tests;
