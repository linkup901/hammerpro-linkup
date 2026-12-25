//! CSEET: the "3D skybox alignment" entry of Check for problems, on a worker. When it runs follows its row in
//! Checks and automation (`sky_alignment`: on or off, severity, after edits, on save, on a timer, manual).

use std::time::{Duration, Instant};

use hp_app::AppState;
use hp_app::automation::{self, Timing};
use hp_app::runtime::HealthRuntime;
use hp_app::sky_align::{self, CHECK_ID, SkyAlignJob, SkyAlignRun};
use hp_app::state::AssetStatus;
use hp_editor::sky_align::SkyAlignOptions;

/// Map content, game content and the choices of the check.
type Want = (u64, u64, u64);

#[derive(Default)]
pub(crate) struct SkyChecks {
    seen: Option<Want>,
    changed_at: Option<Instant>,
    done: Option<Want>,
    ran_at: Option<Instant>,
    forced: bool,
    run: Option<(SkyAlignRun, Want, u64)>,
}

impl SkyChecks {
    pub(crate) fn force(&mut self) {
        self.forced = true;
    }

    /// True while a check runs or waits for its moment.
    pub(crate) fn tick(&mut self, state: &mut AppState) -> bool {
        let layers = automation::layers(state);
        let choice = layers.check(CHECK_ID);
        let quiet = layers.quiet();
        let key = layers.key();
        if !choice.enabled {
            self.run = None;
            self.done = None;
            self.forced = false;
            if state.runtime.health.sky_align_serial.is_some() {
                state.runtime.health.set_sky_align(Vec::new(), None);
            }
            return false;
        }
        let serial = state.doc.content_serial();
        let want = (serial, state.assets.fs().map_or(0, |f| f.generation()), key);
        if let Some((run, w, s)) = &self.run {
            if *s != serial {
                self.run = None; // the map changed: this result would be old
            } else {
                match run.poll() {
                    None => return true,
                    Some(result) => {
                        let problems = result.map(|r| sky_align::problems(&r)).unwrap_or_default();
                        self.done = Some(*w);
                        self.run = None;
                        self.ran_at = Some(Instant::now());
                        state.runtime.health.set_sky_align(problems, Some(serial));
                    }
                }
            }
        }
        if self.done == Some(want) && !self.forced {
            return false;
        }
        if !self.forced {
            let due = match choice.timing {
                Timing::Live => true,
                Timing::OnSave => !state.doc.is_dirty(),
                Timing::Timer => {
                    let every = choice.every.duration().unwrap_or(Duration::MAX);
                    self.ran_at.is_none_or(|t| t.elapsed() >= every)
                }
                Timing::Manual => false,
            };
            if !due || quiet || !state.settings.health.live_checks {
                return false;
            }
        }
        if self.seen != Some(want) || HealthRuntime::user_busy(state) {
            self.seen = Some(want);
            self.changed_at = Some(Instant::now());
        }
        let early = self.changed_at.is_some_and(|t| t.elapsed() < state.settings.health.check_delay());
        if HealthRuntime::user_busy(state)
            || matches!(state.assets.status(), AssetStatus::Mounting)
            || (early && !self.forced)
        {
            return true;
        }
        self.forced = false;
        match SkyAlignJob::new(state, &SkyAlignOptions::default()) {
            Ok(job) => {
                self.run = Some((SkyAlignRun::start(job, || {}), want, serial));
                true
            }
            Err(_) => {
                // No sky camera, or nothing to compare: nothing to say here.
                self.done = Some(want);
                state.runtime.health.set_sky_align(Vec::new(), Some(serial));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_without_a_sky_camera_is_quiet_and_the_check_can_be_off() {
        let mut state = hp_app::testing::test_state();
        let mut c = SkyChecks::default();
        c.force();
        assert!(!c.tick(&mut state));
        assert_eq!(state.runtime.health.sky_align_serial, Some(state.doc.content_serial()));
        assert!(state.runtime.health.sky_align.is_empty());
        automation::apply_command(&mut state, "map sky_alignment enabled off").expect("off");
        assert!(!c.tick(&mut state));
        assert!(state.runtime.health.sky_align_serial.is_none());
    }

    #[test]
    fn the_background_check_reports_and_follows_edits() {
        let mut state = hp_app::testing::test_state();
        state.settings.health.check_delay_ms = 0;
        // A sky camera in the open: its room is not closed.
        let id = state.doc.create_point_entity("sky_camera", glam::DVec3::new(0.0, 0.0, 9000.0), &[]).expect("camera");
        let mut c = SkyChecks::default();
        c.force();
        let wait = |c: &mut SkyChecks, state: &mut AppState| {
            let start = Instant::now();
            while state.runtime.health.sky_align_serial != Some(state.doc.content_serial()) {
                c.tick(state);
                assert!(start.elapsed() < Duration::from_secs(20), "no result");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait(&mut c, &mut state);
        let codes: Vec<_> = state.runtime.health.problems.iter().map(|p| p.code).collect();
        assert!(codes.contains(&"sky_align_outside_room"), "{codes:?}");
        state.doc.delete(&[hp_editor::ObjRef::Entity(id)]).expect("delete");
        c.force();
        wait(&mut c, &mut state);
        assert!(state.runtime.health.sky_align.is_empty());
    }
}
