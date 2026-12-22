//! The cinematic clock: time comes from the frame number and the frame rate, never from the wall clock, so
//! a take renders the same frames however long each frame takes.

use serde::{Deserialize, Serialize};

pub const FPS_CHOICES: [u32; 3] = [24, 30, 60];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CinematicClock {
    pub fps: u32,
    pub frame: u64,
}

impl CinematicClock {
    pub fn new(fps: u32) -> Self {
        Self { fps: fps.max(1), frame: 0 }
    }

    /// Seconds of the current frame (exact: frame / fps).
    pub fn time(&self) -> f64 {
        self.frame as f64 / f64::from(self.fps.max(1))
    }

    pub fn time_of(&self, frame: u64) -> f64 {
        frame as f64 / f64::from(self.fps.max(1))
    }

    pub fn advance(&mut self) {
        self.frame += 1;
    }

    pub fn seek_frame(&mut self, frame: u64) {
        self.frame = frame;
    }

    /// The frame at or before `seconds`.
    pub fn frame_at(&self, seconds: f64) -> u64 {
        if !seconds.is_finite() || seconds <= 0.0 {
            return 0;
        }
        (seconds * f64::from(self.fps.max(1)) + 1e-9).floor() as u64
    }

    /// Frames in a take of `duration` seconds: frame 0 is at 0 s and the last frame is at the end.
    pub fn frames_for(&self, duration: f64) -> u64 {
        if !duration.is_finite() || duration <= 0.0 {
            return 1;
        }
        (duration * f64::from(self.fps.max(1))).round() as u64 + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_frame_times() {
        let mut c = CinematicClock::new(24);
        assert_eq!(c.frames_for(5.0), 121);
        for _ in 0..48 {
            c.advance();
        }
        assert_eq!(c.time(), 2.0);
        assert_eq!(c.frame_at(2.0), 48);
        assert_eq!(c.frame_at(1.999), 47);
        assert_eq!(CinematicClock::new(30).time_of(45), 1.5);
        assert_eq!(CinematicClock::new(0).fps, 1);
        // Same frame, same time, whatever happened in between.
        let mut a = CinematicClock::new(60);
        a.seek_frame(600);
        assert_eq!(a.time().to_bits(), 10.0f64.to_bits());
    }
}
