//! CSEET Precision Placement: the plain types of the contact engine.
//!
//! Every distance is in Hammer units and signed: positive is a gap, negative is a depth.
//! Every position is in world space unless said otherwise. No type here knows the editor,
//! the renderer or the user interface.

use glam::DVec3;
use hp_geom::Aabb;

/// What a receiving surface belongs to. The numbers are the VMF ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ReceiverId {
    /// A world brush (or the displacements on it).
    Solid(u32),
    /// A prop, a brush entity or an instance.
    Entity(u32),
}

impl ReceiverId {
    pub fn id(self) -> u32 {
        match self {
            ReceiverId::Solid(i) | ReceiverId::Entity(i) => i,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReceiverKind {
    Brush,
    Displacement,
    Model,
    Instance,
}

/// Which geometry of the objects is measured (spec section 10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShapeMode {
    /// Brush faces, displacement mesh and render mesh, whatever each object has.
    #[default]
    Auto,
    /// The bounding box of the moving object and of the models around it.
    BoundingBox,
    /// The collision model (.phy) of the models.
    Collision,
    /// Render meshes only: brushes and displacements are not receivers.
    RenderMesh,
    /// Brush faces are the only receivers.
    BrushFaces,
    /// Displacements are the only receivers.
    Displacement,
    /// The user's own contact points of the moving object, against every receiver.
    CustomPoints,
}

impl ShapeMode {
    pub const ALL: [ShapeMode; 7] = [
        ShapeMode::Auto,
        ShapeMode::BoundingBox,
        ShapeMode::Collision,
        ShapeMode::RenderMesh,
        ShapeMode::BrushFaces,
        ShapeMode::Displacement,
        ShapeMode::CustomPoints,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ShapeMode::Auto => "auto",
            ShapeMode::BoundingBox => "bounding_box",
            ShapeMode::Collision => "collision",
            ShapeMode::RenderMesh => "render_mesh",
            ShapeMode::BrushFaces => "brush_faces",
            ShapeMode::Displacement => "displacement",
            ShapeMode::CustomPoints => "custom_points",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id().eq_ignore_ascii_case(s.trim()))
    }
}

/// The words of the distance indicator (spec section 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContactStatus {
    Separated,
    Approaching,
    AlmostTouching,
    Contact,
    Penetrating,
    Intersecting,
}

/// Where one status ends and the next begins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactLevels {
    /// Within this distance of 0 (either side) it is a contact. The number shown stays true.
    pub tolerance: f64,
    /// Gaps up to this one are almost touching.
    pub almost: f64,
    /// Gaps up to this one are approaching, larger ones are separated.
    pub approach: f64,
    /// Depths up to this one are penetrating, larger ones are intersecting.
    pub deep: f64,
}

impl Default for ContactLevels {
    fn default() -> Self {
        Self { tolerance: 0.01, almost: 0.5, approach: 4.0, deep: 1.0 }
    }
}

impl ContactLevels {
    pub fn status(&self, distance: f64) -> ContactStatus {
        if distance.abs() <= self.tolerance + 1e-9 {
            ContactStatus::Contact
        } else if distance > self.approach {
            ContactStatus::Separated
        } else if distance > self.almost {
            ContactStatus::Approaching
        } else if distance > 0.0 {
            ContactStatus::AlmostTouching
        } else if distance >= -self.deep {
            ContactStatus::Penetrating
        } else {
            ContactStatus::Intersecting
        }
    }
}

/// The moving object against one receiver.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReceiverContact {
    /// Index for [`super::ContactScene::receiver`] and the other per-receiver calls.
    pub receiver: usize,
    pub id: ReceiverId,
    pub kind: ReceiverKind,
    /// VMF side index for brushes and displacements, model triangle tag otherwise.
    pub face: u32,
    /// + gap (the shortest distance), - depth (the shortest way out along `normal`).
    pub distance: f64,
    /// The nearest point of the moving object, or its deepest one when it is inside.
    pub on_moving: DVec3,
    /// The matching point on the receiver's surface.
    pub on_receiver: DVec3,
    /// Unit, away from the receiver: moving by `normal * -distance` closes the gap or clears
    /// the overlap with this receiver.
    pub normal: DVec3,
    /// The moving object is completely inside the receiver.
    pub contained: bool,
}

/// The answer of [`super::ContactScene::probe`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContactReport {
    /// Most important first: overlaps from the deepest, then gaps from the smallest.
    /// Only receivers within the scene's reach.
    pub contacts: Vec<ReceiverContact>,
    /// Bounds of the moving object at the probed place.
    pub bounds: Option<Aabb>,
}

impl ContactReport {
    pub fn nearest(&self) -> Option<&ReceiverContact> {
        self.contacts.first()
    }

    pub fn of(&self, id: ReceiverId) -> Option<&ReceiverContact> {
        self.contacts.iter().find(|c| c.id == id)
    }
}

/// The exact area where the moving object touches one receiver (within the tolerance).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContactArea {
    /// Convex polygons on the receiver's surface.
    pub polygons: Vec<Vec<DVec3>>,
    /// Touching corners and edges that have no area.
    pub points: Vec<DVec3>,
    /// Sum of the polygon areas, square units.
    pub area: f64,
}

/// The part of the moving object that is inside one receiver.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BuriedPart {
    /// Triangles of the moving object, cut at the receiver's surface.
    pub triangles: Vec<[DVec3; 3]>,
    /// The line where both surfaces cross.
    pub outline: Vec<[DVec3; 2]>,
    /// The cut was simplified because the meshes are very dense.
    pub approximate: bool,
}

/// The first thing the moving object meets on its way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CastHit {
    /// Way travelled along the (unit) direction.
    pub t: f64,
    pub point: DVec3,
    /// Unit, against the direction.
    pub normal: DVec3,
    pub receiver: usize,
    pub id: ReceiverId,
    pub kind: ReceiverKind,
    pub face: u32,
}

/// A point on a receiving surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfacePoint {
    pub distance: f64,
    pub point: DVec3,
    pub normal: DVec3,
    pub receiver: usize,
    pub id: ReceiverId,
    pub kind: ReceiverKind,
    pub face: u32,
}
