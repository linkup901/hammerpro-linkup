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
    pub inspect: InspectRuntime,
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
            inspect: InspectRuntime::default(),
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

/// Overlaps, gaps and floating objects of this map that are intended (contact inspector),
/// kept in the map's sidecar, never in the VMF.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AcceptedContacts {
    pub keys: std::collections::BTreeSet<String>,
}

impl crate::sidecar::SidecarSection for AcceptedContacts {
    const NAME: &'static str = "contact_accepted";
}

/// The user's own contact points per model, in the model's space (before `modelscale`), kept
/// in the map's sidecar.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ContactPoints {
    pub models: std::collections::BTreeMap<String, Vec<[f64; 3]>>,
}

impl crate::sidecar::SidecarSection for ContactPoints {
    const NAME: &'static str = "contact_points";
}

/// What the contact inspector can find.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InspectKind {
    /// A prop hangs above the surface below it.
    Floating,
    /// A prop is sunk into the surface it stands on.
    Buried,
    /// A prop stands on fewer feet than it needs to carry its weight.
    Unsupported,
    /// A picture, a board or a shelf hangs in the air in front of its wall.
    WallGap,
    /// The end of a beam stops just before the surface ahead of it.
    BeamGap,
    /// Two brushes nearly touch.
    BrushGap,
    /// Two big (modular) models nearly touch.
    ModelGap,
    /// Two brushes side by side are not quite in one plane.
    Misaligned,
    /// Two visible faces lie in the same plane and overlap (flicker).
    Coplanar,
}

impl InspectKind {
    pub const ALL: [InspectKind; 9] = [
        InspectKind::Floating,
        InspectKind::Buried,
        InspectKind::Unsupported,
        InspectKind::WallGap,
        InspectKind::BeamGap,
        InspectKind::BrushGap,
        InspectKind::ModelGap,
        InspectKind::Misaligned,
        InspectKind::Coplanar,
    ];

    pub fn id(self) -> &'static str {
        match self {
            InspectKind::Floating => "floating",
            InspectKind::Buried => "buried",
            InspectKind::Unsupported => "unsupported",
            InspectKind::WallGap => "wall_gap",
            InspectKind::BeamGap => "beam_gap",
            InspectKind::BrushGap => "brush_gap",
            InspectKind::ModelGap => "model_gap",
            InspectKind::Misaligned => "misaligned",
            InspectKind::Coplanar => "coplanar",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.id().eq_ignore_ascii_case(s.trim()))
    }
}

/// One place the inspector found.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectFinding {
    pub kind: InspectKind,
    /// The object that would move or change first, then the other one.
    pub objects: Vec<hp_editor::ObjRef>,
    /// The face of the first object that is meant (brushes).
    pub side: Option<usize>,
    pub at: DVec3,
    /// Away from the other object, for the contact camera.
    pub normal: DVec3,
    /// + gap, - depth, or the area of overlapping coplanar faces.
    pub value: f64,
    pub name: String,
    pub other: String,
    pub fixable: bool,
    /// Shown as one line with a count instead of one by one.
    pub group: Option<InspectGroup>,
}

/// Findings that are one line together until the user opens them.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InspectGroup {
    /// The same model at the same height, or the same joint, three times or more.
    Same { kind: InspectKind, what: String, hundredths: i64 },
    /// Up to one unit: real, but hard to see.
    Small,
}

impl InspectFinding {
    /// Stable name of this place for the accepted list.
    pub fn key(&self) -> String {
        let mut ids: Vec<String> = self
            .objects
            .iter()
            .map(|o| match o {
                hp_editor::ObjRef::Solid(i) => format!("s{i}"),
                hp_editor::ObjRef::Entity(i) => format!("e{i}"),
            })
            .collect();
        ids.sort();
        format!("{}:{}", self.kind.id(), ids.join("+"))
    }
}

/// The state of the inspector part of the panel.
#[derive(Clone, Debug, Default)]
pub struct InspectRuntime {
    pub running: bool,
    pub findings: Vec<InspectFinding>,
    /// Content serial of the map the findings belong to.
    pub serial: Option<u64>,
    pub selected: Option<usize>,
    pub kind: Option<InspectKind>,
    pub show_accepted: bool,
    /// The groups that are listed one by one.
    pub open: std::collections::BTreeSet<InspectGroup>,
    pub millis: u64,
}
