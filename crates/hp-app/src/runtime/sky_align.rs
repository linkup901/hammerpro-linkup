//! CSEET: `state.runtime.sky_align`: the last 3D skybox alignment report of the open map and what of it is shown.

use std::sync::Arc;
use std::time::Instant;

use hp_editor::Id;
use hp_editor::sky_align::{SkyAlignError, SkyAlignReport, SkyFixPlan, SkyFixRequest};

use crate::sky_align::{SkyAlignJob, SkyAlignRun};

/// What a report was made for. A report with another key is out of date.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CheckKey {
    pub map: u64,
    pub revision: u64,
    pub camera: Option<Id>,
    pub tolerance: f64,
}

/// A fix planned and drawn, waiting for Apply.
#[derive(Clone, Debug)]
pub struct FixPreview {
    pub request: SkyFixRequest,
    pub plan: SkyFixPlan,
    pub revision: u64,
    pub map: u64,
    /// The fix is in the map for a look ("With the fix"): the revision it made. Taken out again by "Before" and
    /// Cancel; an edit made on top of it keeps it as the ordinary undo step it is.
    pub shown: Option<u64>,
    /// It was in the map before: showing it again is a redo.
    pub tried: bool,
    /// "Repair everything": what it did (then `plan` only lists what was left alone).
    pub all: Option<Arc<crate::sky_align::RepairAll>>,
}

impl FixPreview {
    /// How many objects it changes.
    pub fn changes(&self) -> usize {
        self.all.as_ref().map_or(self.plan.len(), |a| a.steps.iter().map(|(_, n)| n).sum())
    }
}

#[derive(Default)]
pub struct SkyAlignRuntime {
    pub room: crate::sky_view::RoomCache,
    pub report: Option<Arc<SkyAlignReport>>,
    pub error: Option<SkyAlignError>,
    /// What `report` or `error` was made for.
    pub key: Option<CheckKey>,
    pub job: Option<Arc<SkyAlignJob>>,
    pub(crate) run: Option<(CheckKey, SkyAlignRun)>,
    /// The key last seen and since when: a drag does not start a check every frame.
    pub(crate) seen: Option<(CheckKey, Instant)>,
    /// "Refresh": check now, even when nothing changed.
    pub refresh: bool,
    /// Index of the chosen finding in the report.
    pub selected: Option<usize>,
    /// Samples of the report where "Walk the edge" stops.
    pub stops: Vec<usize>,
    pub stop: Option<usize>,
    pub playing: bool,
    pub next_at: f64,
    pub preview: Option<FixPreview>,
    /// Goes up with everything the overlay draws.
    pub version: u64,
}

impl std::fmt::Debug for SkyAlignRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SkyAlignRuntime")
            .field("key", &self.key)
            .field("findings", &self.report.as_ref().map(|r| r.findings.len()))
            .field("running", &self.run.is_some())
            .field("selected", &self.selected)
            .field("stop", &self.stop)
            .finish_non_exhaustive()
    }
}

impl SkyAlignRuntime {
    pub fn running(&self) -> bool {
        self.run.is_some()
    }
}
