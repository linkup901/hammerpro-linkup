//! CSEET: 3D skybox alignment. Compares the ground of the 3D sky room, mapped back into the world, with the
//! ground of the playable map, and lists where the two do not continue each other.
//!
//! Plain data, no egui. Two halves, so the slow one can run on a worker thread:
//! - [`collect`] copies what is needed out of the document (UI thread, a few milliseconds);
//! - [`analyse`] does the work on that copy. It can be cancelled and never touches the document.
//!
//! A world point `P` shows in the sky room at `camera + P / scale`; a sky point `S` maps back to
//! `(S - camera) * scale` ([`SkySpace`]). Every height and distance of the report is in WORLD units unless a
//! field says otherwise.
//!
//! Sky ground that lies lower than the map INSIDE the map's outline is correct (VRAD bakes the map black
//! otherwise) and is never reported.

mod analyse;
mod field;
mod fix;
mod front;
mod level;
mod scene;
#[cfg(test)]
mod tests;
mod water;
mod work;

use glam::DVec3;
use hp_geom::Aabb;

use crate::{Id, ObjRef};

pub use analyse::analyse;
pub use fix::{plan_fix, spots};
pub use scene::{SkyScene, WaterFn, collect, water_by_name};

/// What the analysis looks for and how strict it is. All lengths in world units.
#[derive(Clone, Debug, PartialEq)]
pub struct SkyAlignOptions {
    /// The sky camera to check (None: the one the game uses, the last of the map).
    pub camera: Option<Id>,
    /// Sky ground up to this much higher than the edge is fine.
    pub height_tolerance: f64,
    /// The sky ground may lie this far under the edge: it is usually laid a little lower on purpose, and the
    /// edge of the map hides it.
    pub sink_tolerance: f64,
    /// Distance between two samples along the map's edge (raised by itself on huge maps).
    pub edge_step: f64,
    /// How far outside the edge sky ground is looked for before the spot counts as "no sky ground".
    pub reach: f64,
    /// Sky ground steeper than this (degrees) outside the map is a cliff.
    pub cliff_slope: f64,
    /// A cliff lower than this is ignored.
    pub cliff_height: f64,
    /// A sky prop may stand this far above or below the sky ground.
    pub prop_tolerance: f64,
    /// Sky props do not stand on ground steeper than this (degrees).
    pub prop_slope: f64,
    /// Check the props of the sky room.
    pub props: bool,
    /// Eye height of the player for the visibility test.
    pub eye_height: f64,
}

impl Default for SkyAlignOptions {
    fn default() -> Self {
        Self {
            camera: None,
            height_tolerance: 16.0,
            sink_tolerance: 32.0,
            edge_step: 128.0,
            reach: 1024.0,
            cliff_slope: 60.0,
            cliff_height: 256.0,
            prop_tolerance: 32.0,
            prop_slope: 50.0,
            props: true,
            eye_height: 64.0,
        }
    }
}

/// The mapping between the world and the sky room of one camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkySpace {
    pub camera: DVec3,
    pub scale: f64,
}

impl SkySpace {
    /// Where the world point `p` shows in the sky room.
    pub fn to_sky(&self, p: DVec3) -> DVec3 {
        self.camera + p / self.scale
    }
    /// The world point the sky room point `s` stands for.
    pub fn to_world(&self, s: DVec3) -> DVec3 {
        (s - self.camera) * self.scale
    }
}

/// How the sky continues the world at one point of the map's edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EdgeStatus {
    /// Within the tolerance.
    #[default]
    Ok,
    /// The sky ground is too high.
    StepUp,
    /// The sky ground is too low.
    StepDown,
    /// Sky ground exists further out, but not right at the edge.
    Gap,
    /// No sky ground within reach.
    NoSky,
    /// A wall or a building closes the map here: no sky is seen past this point.
    Closed,
}

/// One point of the edge of the playable ground.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeSample {
    /// The point on the edge, on the world's ground.
    pub world_pos: DVec3,
    /// Horizontal unit vector pointing out of the map.
    pub outward: DVec3,
    /// Height of the world's ground (None only if it could not be measured).
    pub world_z: Option<f64>,
    /// Height of the sky ground just outside the edge, in world units.
    pub sky_z: Option<f64>,
    /// `sky_z - world_z`: positive = the sky ground is too high. None as well where the edge drops into sky water
    /// right behind it: that is a bank, not a step.
    pub delta: Option<f64>,
    pub status: EdgeStatus,
    /// A player standing on the map's ground can probably see this point (a cheap estimate).
    pub visible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FindingKind {
    /// The same height difference along the whole edge: the camera or the sky ground is off as one piece.
    /// `value` = how much too high the sky ground is (world units; negative: too low).
    WrongScaleOrCamera,
    /// No sky ground beyond the edge. `value` = width of the gap (or the reach, when nothing was found).
    Gap,
    /// A tile is missing inside the sky ground. `value` = area in square world units.
    HoleInSky,
    /// The sky ground is higher than the edge. `value` = the step.
    StepUp,
    /// The sky ground is lower than the edge. `value` = the step (positive).
    StepDown,
    /// Very steep sky ground close to the map: sunk ground with no map above it, or a sky hill cut off beside the
    /// map. `value` = its height.
    SkyCliff,
    /// Sky ground above the playable ground inside the outline: VRAD bakes the map black there.
    /// `value` = how much too high.
    SkyAboveWorld,
    /// Two sky displacements whose shared edge does not meet. `value` = the largest opening.
    UnsewnSkySeam,
    /// A sky prop above the sky ground. `value` = the height of its base above the ground.
    FloatingSkyProp,
    /// A sky prop mostly under the sky ground. `value` = the depth of its base.
    SunkSkyProp,
    /// A sky prop where nothing would stand: in a river, across the rim of the map, or on ground steeper than
    /// [`SkyAlignOptions::prop_slope`]. `value` = the slope in degrees (0 in water and at the rim).
    MisplacedSkyProp,
    /// A sky prop inside the map's outline: it shows through the map's sky as a floating object.
    SkyPropInsideMap,
    /// Water that leaves the map does not go on in the sky room: another height, or a piece missing. `value` =
    /// the height difference (positive: the sky water is too high), or the length of the gap when the heights
    /// agree.
    WaterBreak,
    /// The view of the 2D sky below the horizon through a narrow slot in the ground. `value` = its width in degrees.
    SkyBelowHorizon,
    /// Sky ground stands between a player and another part of the map. The map is drawn over the sky room, so that part
    /// shows through the sky hill. `value` = how much too high the hill is.
    SkyInFrontOfMap,
    /// The sky room is not closed, or something that belongs to it lies outside.
    OutsideRoom,
}

impl FindingKind {
    pub const ALL: [FindingKind; 16] = [
        FindingKind::WrongScaleOrCamera,
        FindingKind::Gap,
        FindingKind::HoleInSky,
        FindingKind::StepUp,
        FindingKind::StepDown,
        FindingKind::SkyCliff,
        FindingKind::SkyAboveWorld,
        FindingKind::UnsewnSkySeam,
        FindingKind::FloatingSkyProp,
        FindingKind::SunkSkyProp,
        FindingKind::MisplacedSkyProp,
        FindingKind::SkyPropInsideMap,
        FindingKind::WaterBreak,
        FindingKind::SkyBelowHorizon,
        FindingKind::SkyInFrontOfMap,
        FindingKind::OutsideRoom,
    ];

    /// Stable machine name (MCP, settings, translation keys).
    pub fn name(self) -> &'static str {
        match self {
            FindingKind::WrongScaleOrCamera => "wrong_scale_or_camera",
            FindingKind::Gap => "gap",
            FindingKind::HoleInSky => "hole_in_sky",
            FindingKind::StepUp => "step_up",
            FindingKind::StepDown => "step_down",
            FindingKind::SkyCliff => "sky_cliff",
            FindingKind::SkyAboveWorld => "sky_above_world",
            FindingKind::UnsewnSkySeam => "unsewn_sky_seam",
            FindingKind::FloatingSkyProp => "floating_sky_prop",
            FindingKind::SunkSkyProp => "sunk_sky_prop",
            FindingKind::MisplacedSkyProp => "misplaced_sky_prop",
            FindingKind::SkyPropInsideMap => "sky_prop_inside_map",
            FindingKind::WaterBreak => "water_break",
            FindingKind::SkyBelowHorizon => "sky_below_horizon",
            FindingKind::SkyInFrontOfMap => "sky_in_front_of_map",
            FindingKind::OutsideRoom => "outside_room",
        }
    }

    pub fn parse(s: &str) -> Option<FindingKind> {
        let s = s.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|k| k.name() == s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FindingSeverity {
    /// Probably not seen by a player, or harmless.
    Low,
    /// May be seen: the tool could not decide.
    Medium,
    /// Can be seen from the playable ground (or bakes the map black).
    High,
}

impl FindingSeverity {
    pub fn name(self) -> &'static str {
        match self {
            FindingSeverity::Low => "low",
            FindingSeverity::Medium => "medium",
            FindingSeverity::High => "high",
        }
    }
}

/// What a finding could not measure or had to assume. Codes, not text: the UI translates them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FindingNote {
    /// The model could not be read: only its origin was compared.
    OriginOnly,
    /// Visibility is an estimate from the height of the ground; props and buildings are not considered.
    VisibilityGuess,
    /// There is no sky ground at all: this may be on purpose (cliffs, water, a city).
    MayBeOnPurpose,
    /// The edge of the map runs up a bank as steep right there: the sky ground carries it on.
    ContinuesTheEdge,
    /// The prop stands in water.
    InWater,
    /// On the rim of the map: the sky ground looks over it, or the prop stands across it.
    AtTheEdge,
    /// The map's own water stops short of its edge (`value` = the gap): the sky room cannot repair that.
    MapWaterEnds,
    /// Sky ground crosses the river (`value` = its height above the water).
    GroundOverWater,
    /// No sky ground under the prop at all.
    NoGroundBelow,
    /// The sky_camera has angles; Source ignores them, and so does this check.
    CameraAnglesIgnored,
    /// The scale key of the sky_camera is not usable; 16 is assumed.
    BadScale,
}

impl FindingNote {
    pub fn name(self) -> &'static str {
        match self {
            FindingNote::OriginOnly => "origin_only",
            FindingNote::VisibilityGuess => "visibility_guess",
            FindingNote::MayBeOnPurpose => "may_be_on_purpose",
            FindingNote::ContinuesTheEdge => "continues_the_edge",
            FindingNote::InWater => "in_water",
            FindingNote::AtTheEdge => "at_the_edge",
            FindingNote::MapWaterEnds => "map_water_ends",
            FindingNote::GroundOverWater => "ground_over_water",
            FindingNote::NoGroundBelow => "no_ground_below",
            FindingNote::CameraAnglesIgnored => "camera_angles_ignored",
            FindingNote::BadScale => "bad_scale",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub kind: FindingKind,
    pub severity: FindingSeverity,
    /// Where it shows in the world (centre of the worst spot).
    pub world_pos: DVec3,
    /// The same point in the sky room (where the geometry to edit is).
    pub sky_pos: DVec3,
    /// Bounds in the world.
    pub extent: Aabb,
    /// The measure of the fault, see [`FindingKind`].
    pub value: f64,
    /// The sky room objects involved (may be empty for a gap).
    pub objects: Vec<ObjRef>,
    pub notes: Vec<FindingNote>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkyAlignStats {
    pub world_triangles: usize,
    pub sky_triangles: usize,
    pub sky_displacements: usize,
    pub sky_props: usize,
    /// Sky props whose model could not be read.
    pub props_without_model: usize,
    pub edge_ok: usize,
    pub edge_open: usize,
    pub edge_closed: usize,
    /// Median of `delta` over the open edge.
    pub median_delta: Option<f64>,
    /// The sample distance that was really used.
    pub edge_step: f64,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkyAlignReport {
    /// The sky_camera entity.
    pub camera: Id,
    pub space: SkySpace,
    /// Bounds of the sky room, in the room (None: the room is not closed).
    pub room: Option<Aabb>,
    /// The outline of the playable ground as line segments on that ground.
    pub footprint: Vec<[DVec3; 2]>,
    pub samples: Vec<EdgeSample>,
    /// Worst first.
    pub findings: Vec<Finding>,
    pub stats: SkyAlignStats,
}

impl SkyAlignReport {
    pub fn count(&self, kind: FindingKind) -> usize {
        self.findings.iter().filter(|f| f.kind == kind).count()
    }
    pub fn worst(&self, kind: FindingKind) -> Option<&Finding> {
        self.findings.iter().find(|f| f.kind == kind)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SkyAlignError {
    #[error("the map has no sky_camera")]
    NoSkyCamera,
    #[error("that entity is not a sky_camera with a position")]
    NotASkyCamera,
    #[error("the map has no ground outside the sky room")]
    NoWorldGround,
    #[error("cancelled")]
    Cancelled,
}

/// The real shape of a model, given by the caller (hp-editor has no assets).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PropShape {
    /// Triangles of the render mesh, in model space.
    pub tris: Vec<[DVec3; 3]>,
}

/// Loads the shape of (model path, body); None = not readable. Called from the worker, once per model.
/// `hp_app::sky_align` has the one that reads the game content.
pub type ShapeFn<'a> = &'a (dyn Fn(&str, u32) -> Option<PropShape> + Sync);

/// The solids and entities of one placed func_instance, already in map coordinates.
#[derive(Clone, Debug, Default)]
pub struct PlacedInstance {
    pub entity: Id,
    pub solids: Vec<hp_vmf::Solid>,
    pub entities: Vec<hp_vmf::Entity>,
}

/// The repairs, quickest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SkyFixKind {
    /// Move the ground and props of the sky room up or down by the constant offset.
    OffsetGround,
    /// The same result by moving only the sky_camera.
    OffsetCamera,
    /// Raise or lower the vertices of the sky displacements at the map's edge to the world's edge.
    MatchEdge,
    /// Bring sky water that continues the map's water to its height, close the gaps in it and lay the bed under it.
    MatchWater,
    /// Put floating and sunk sky props on the sky ground, and props in water or on steep ground beside it.
    DropProps,
    /// Delete the sky props inside the map's outline.
    RemoveInsideProps,
    /// Fill holes and gaps with new sky displacement tiles.
    FillHoles,
    /// Carry the map's own river on to the edge of the map with copies of its last water brushes. It adds brushes
    /// to the playable map, so it is never part of any "repair everything" and only runs when it is asked for.
    ExtendMapWater,
    /// Plant the sky tiles in `only` like the ground around them: copies of the props there, as dense. Never part of
    /// the other repairs.
    PlantProps,
}

impl SkyFixKind {
    pub const ALL: [SkyFixKind; 9] = [
        SkyFixKind::OffsetGround,
        SkyFixKind::OffsetCamera,
        SkyFixKind::MatchEdge,
        SkyFixKind::MatchWater,
        SkyFixKind::DropProps,
        SkyFixKind::RemoveInsideProps,
        SkyFixKind::FillHoles,
        SkyFixKind::ExtendMapWater,
        SkyFixKind::PlantProps,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SkyFixKind::OffsetGround => "offset_ground",
            SkyFixKind::OffsetCamera => "offset_camera",
            SkyFixKind::MatchEdge => "match_edge",
            SkyFixKind::MatchWater => "match_water",
            SkyFixKind::DropProps => "drop_props",
            SkyFixKind::RemoveInsideProps => "remove_inside_props",
            SkyFixKind::FillHoles => "fill_holes",
            SkyFixKind::ExtendMapWater => "extend_map_water",
            SkyFixKind::PlantProps => "plant_props",
        }
    }

    pub fn parse(s: &str) -> Option<SkyFixKind> {
        let s = s.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|k| k.name() == s)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkyFixRequest {
    pub kind: SkyFixKind,
    /// Only these objects (empty: everything the report lists for this fix).
    pub only: Vec<ObjRef>,
    /// MatchEdge: over how many world units the change fades out (more where the step is high).
    pub blend: f64,
    /// MatchEdge: also smooth the steep sky ground near the map ([`FindingKind::SkyCliff`]).
    pub cliffs: bool,
}

impl SkyFixRequest {
    pub fn new(kind: SkyFixKind) -> Self {
        Self { kind, only: Vec::new(), blend: 1600.0, cliffs: true }
    }
}

/// Why an object was left alone. Codes, translated by the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SkyFixSkip {
    /// The seam is not off by one constant.
    NoConstantOffset,
    /// The sky ground there is a brush or a model, not a displacement.
    NotADisplacement,
    /// No sky ground under the prop.
    NoGroundBelow,
    /// Only water or steep ground within reach of the prop.
    NoSensibleGround,
    /// The model could not be read.
    NoModel,
    /// It belongs to an instance: edit the instance file.
    InInstance,
    /// The hole does not fit the tile grid of its neighbours.
    NoTileFits,
    /// The water is not a plain box brush.
    NotABox,
    /// Hardly any props around the tile to copy.
    NothingToCopy,
}

impl SkyFixSkip {
    pub fn name(self) -> &'static str {
        match self {
            SkyFixSkip::NoConstantOffset => "no_constant_offset",
            SkyFixSkip::NotADisplacement => "not_a_displacement",
            SkyFixSkip::NoGroundBelow => "no_ground_below",
            SkyFixSkip::NoSensibleGround => "no_sensible_ground",
            SkyFixSkip::NoModel => "no_model",
            SkyFixSkip::InInstance => "in_instance",
            SkyFixSkip::NoTileFits => "no_tile_fits",
            SkyFixSkip::NotABox => "not_a_box",
            SkyFixSkip::NothingToCopy => "nothing_to_copy",
        }
    }
}

/// What a fix would do. Nothing is changed until [`Document::apply_sky_fix`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkyFixPlan {
    /// Objects moved as they are (sky room units).
    pub moves: Vec<(ObjRef, DVec3)>,
    /// New displacement data of sky tiles.
    pub tiles: Vec<(crate::FaceRef, hp_vmf::DispInfo)>,
    pub remove: Vec<ObjRef>,
    /// New brushes: sky tiles with a displacement on top, and water (ids are given when applied).
    pub create: Vec<hp_vmf::Solid>,
    /// New props: a copy of this one, moved (sky room units) and turned by so many degrees around its origin.
    pub plant: Vec<(ObjRef, DVec3, f64)>,
    /// Before/after lines in the sky room, for a preview.
    pub preview: Vec<[DVec3; 2]>,
    pub skipped: Vec<(Option<ObjRef>, SkyFixSkip)>,
}

impl SkyFixPlan {
    /// How many objects change.
    pub fn len(&self) -> usize {
        self.moves.len() + self.tiles.len() + self.remove.len() + self.create.len() + self.plant.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
