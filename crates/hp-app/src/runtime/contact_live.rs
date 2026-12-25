//! CSEET Precision Placement: what Contact Assist shows right now. Filled by the program from the contact engine,
//! read by the viewport layer and the selection tool. Plain data, no measuring here.

use std::sync::{Arc, Mutex, MutexGuard};

use glam::{DMat4, DVec3};
use hp_editor::ObjRef;
use hp_shape::contact::{ContactScene, ContactStatus, ReceiverId};

/// The colour and the words of a contact (Isa's two tables).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ContactState {
    #[default]
    Separated,
    Approaching,
    AlmostTouching,
    Contact,
    Penetrating,
    Intersecting,
    Locked,
    /// Inside a surface it was already embedded in before the drag, no deeper than then: meant that way.
    Embedded,
}

impl ContactState {
    pub const ALL: [ContactState; 8] = [
        ContactState::Separated,
        ContactState::Approaching,
        ContactState::AlmostTouching,
        ContactState::Contact,
        ContactState::Penetrating,
        ContactState::Intersecting,
        ContactState::Locked,
        ContactState::Embedded,
    ];

    pub fn of(status: ContactStatus) -> Self {
        match status {
            ContactStatus::Separated => ContactState::Separated,
            ContactStatus::Approaching => ContactState::Approaching,
            ContactStatus::AlmostTouching => ContactState::AlmostTouching,
            ContactStatus::Contact => ContactState::Contact,
            ContactStatus::Penetrating => ContactState::Penetrating,
            ContactStatus::Intersecting => ContactState::Intersecting,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            ContactState::Separated => "separated",
            ContactState::Approaching => "approaching",
            ContactState::AlmostTouching => "almost_touching",
            ContactState::Contact => "contact",
            ContactState::Penetrating => "penetrating",
            ContactState::Intersecting => "intersecting",
            ContactState::Locked => "locked",
            ContactState::Embedded => "embedded",
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            ContactState::Separated => "viewport.contact_separated",
            ContactState::Approaching => "viewport.contact_approaching",
            ContactState::AlmostTouching => "viewport.contact_almost",
            ContactState::Contact => "viewport.contact_contact",
            ContactState::Penetrating => "viewport.contact_penetrating",
            ContactState::Intersecting => "viewport.contact_intersecting",
            ContactState::Locked => "viewport.contact_locked",
            ContactState::Embedded => "viewport.contact_embedded",
        }
    }

    pub fn rgb(self) -> [u8; 3] {
        match self {
            ContactState::Separated => [150, 175, 200],
            ContactState::Approaching => [60, 140, 255],
            ContactState::AlmostTouching => [255, 210, 40],
            ContactState::Contact => [50, 220, 90],
            ContactState::Penetrating | ContactState::Intersecting => [255, 60, 50],
            ContactState::Locked => [190, 90, 255],
            ContactState::Embedded => [205, 170, 125],
        }
    }

    /// Never colour alone: a sign for each state beside the number.
    pub fn symbol(self) -> &'static str {
        match self {
            ContactState::Separated => "\u{2195}",
            ContactState::Approaching => "\u{2193}",
            ContactState::AlmostTouching => "\u{2248}",
            ContactState::Contact => "=",
            ContactState::Penetrating | ContactState::Intersecting => "\u{00d7}",
            ContactState::Locked => "\u{25a0}",
            ContactState::Embedded => "\u{25bc}",
        }
    }

    pub fn overlaps(self) -> bool {
        matches!(self, ContactState::Penetrating | ContactState::Intersecting)
    }
}

/// "+1.25 HU", "0.000 HU", "-0.250 HU": three decimals, so work below the grid stays readable.
pub fn distance_text(d: f64) -> String {
    if !d.is_finite() {
        return "-".to_owned();
    }
    let r = (d * 1000.0).round() / 1000.0;
    if r == 0.0 {
        "0.000 HU".to_owned()
    } else if r > 0.0 {
        format!("+{r:.3} HU")
    } else {
        format!("\u{2212}{:.3} HU", -r)
    }
}

/// Where the selection tool wrote the move of a drag (egui memory), so the distance never covers it.
pub fn readout_id() -> egui::Id {
    egui::Id::new("contact_live_readout")
}

pub type Tri = [DVec3; 3];

/// Where a held object would land.
#[derive(Clone, Debug, PartialEq)]
pub struct Landing {
    /// World move from where the object is now.
    pub offset: DVec3,
    pub distance: f64,
    pub normal: DVec3,
    /// Something is in the way at the landing place.
    pub obstructed: bool,
    pub outline: Vec<[DVec3; 2]>,
    pub footprint: Vec<Tri>,
    /// From the object to its projected place.
    pub links: Vec<[DVec3; 2]>,
}

/// One receiving surface near the moving object.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LivePart {
    pub state: ContactState,
    pub receiver: Option<ReceiverId>,
    pub distance: f64,
    /// The touching area on the receiver.
    pub patch: Vec<Tri>,
    /// The faces facing each other nearest the contact, on both objects.
    pub receiver_faces: Vec<Tri>,
    pub moving_faces: Vec<Tri>,
    /// The part of the moving object inside the receiver, and the line where the two cross.
    pub buried: Vec<Tri>,
    pub crossing: Vec<[DVec3; 2]>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveReport {
    pub state: ContactState,
    /// Gap (+) or depth (-); none when nothing is within reach.
    pub distance: Option<f64>,
    /// Every overlap and the nearest gaps, most important first.
    pub all: Vec<(ReceiverId, f64)>,
    pub on_moving: DVec3,
    pub on_receiver: DVec3,
    pub normal: DVec3,
    pub receiver: Option<ReceiverId>,
    /// The surfaces shown, the one of `distance` first.
    pub parts: Vec<LivePart>,
    pub landing: Option<Landing>,
    /// The name of the shape in use (render mesh, brush faces...).
    pub mode: String,
}

/// Timings of the live measurement (microseconds), for the script and the performance report.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LiveCost {
    pub probes: u64,
    /// The last measuring: the selection tool knows from it whether steering will be dear.
    pub last_us: u64,
    pub total_us: u64,
    pub worst_us: u64,
    pub builds: u64,
    pub build_worst_us: u64,
    /// Where the time went: distances, touching area, buried part, landing.
    pub parts_us: [u64; 4],
    /// Measurings done on another thread, and the longest one a frame had to wait for.
    pub aside: u64,
    pub frame_worst_us: u64,
    /// The magnet key and surface following (they decide the place, so the frame waits for them).
    pub steers: u64,
    pub steer_us: u64,
    pub steer_worst_us: u64,
}

impl LiveCost {
    pub fn probe(&mut self, us: u64) {
        self.probes += 1;
        self.last_us = us;
        self.total_us += us;
        self.worst_us = self.worst_us.max(us);
    }

    pub fn steer(&mut self, us: u64) {
        self.steers += 1;
        self.steer_us += us;
        self.steer_worst_us = self.steer_worst_us.max(us);
    }

    pub fn build(&mut self, us: u64) {
        self.builds += 1;
        self.build_worst_us = self.build_worst_us.max(us);
    }
}

/// The measured surroundings of the moving objects, shared by the drawing and the selection tool.
#[derive(Clone)]
pub struct LiveScene {
    pub scene: Arc<ContactScene>,
    /// Only the brushes and the terrain of it, for surface following (quick, and it never climbs a prop).
    pub world: Option<Arc<ContactScene>>,
    pub objs: Arc<[ObjRef]>,
    /// The directions of the object that may lie on a surface, where the scene was built.
    pub sides: Arc<[DVec3]>,
    /// The move the objects already had when the scene was built.
    pub base: DMat4,
}

impl LiveScene {
    /// The scene's own matrix of a drag matrix.
    pub fn pose(&self, drag: &DMat4) -> DMat4 {
        if self.base == DMat4::IDENTITY { *drag } else { *drag * self.base.inverse() }
    }
}

impl std::fmt::Debug for LiveScene {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveScene").field("objs", &self.objs.len()).finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
pub struct LiveShared {
    pub report: Option<LiveReport>,
    pub scene: Option<LiveScene>,
    pub cost: LiveCost,
}

/// A drag as Contact Assist sees it: copies (Shift) too.
#[derive(Clone, Debug)]
pub struct LiveDrag {
    pub objs: Arc<[ObjRef]>,
    pub matrix: DMat4,
    /// The map already holds the moved objects.
    pub applied: bool,
    /// The revision of the map when the drag began.
    pub revision: u64,
    /// The surface it is held against by the magnet key or by surface following.
    pub held: Option<ReceiverId>,
}

#[derive(Debug, Default)]
pub struct ContactLiveRuntime {
    shared: Arc<Mutex<LiveShared>>,
    pub drag: Option<LiveDrag>,
    /// The magnet key is down during a drag.
    pub magnet: bool,
}

impl ContactLiveRuntime {
    pub fn lock(&self) -> MutexGuard<'_, LiveShared> {
        self.shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The scene of these objects, when it is ready.
    pub fn scene_of(&self, objs: &[ObjRef]) -> Option<LiveScene> {
        self.lock().scene.as_ref().filter(|s| *s.objs == *objs).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_states_follow_the_two_tables_of_the_spec() {
        let levels = crate::settings::ContactLiveSettings::default().levels();
        let of = |d| ContactState::of(levels.status(d));
        assert_eq!(of(8.0), ContactState::Separated);
        assert_eq!(of(1.25), ContactState::Approaching);
        assert_eq!(of(0.125), ContactState::AlmostTouching);
        assert_eq!(of(0.0), ContactState::Contact);
        assert_eq!(of(-0.25), ContactState::Penetrating);
        assert_eq!(of(-4.0), ContactState::Intersecting);
        assert_ne!(of(0.011), ContactState::Contact);
    }

    #[test]
    fn the_number_is_signed_and_true() {
        assert_eq!(distance_text(8.0), "+8.000 HU");
        assert_eq!(distance_text(0.0), "0.000 HU");
        assert_eq!(distance_text(-0.0001), "0.000 HU");
        assert_eq!(distance_text(0.009), "+0.009 HU", "contact within tolerance still shows its true gap");
        assert_eq!(distance_text(-0.25), "\u{2212}0.250 HU");
    }
}
