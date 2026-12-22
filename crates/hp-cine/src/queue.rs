//! The render queue: jobs with ids, a frame timeline over one or more shots, progress, cancel and resume
//! from the last frame written. Rendering itself is done by the editor, one frame at a time, from its frame
//! loop; this module only keeps the state, so it can be tested without a GPU.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::clock::CinematicClock;
use crate::path::Shot;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "state", content = "detail")]
pub enum JobStatus {
    Queued,
    Running,
    Encoding,
    Done,
    Cancelled,
    Failed(String),
}

impl JobStatus {
    pub fn id(&self) -> &'static str {
        match self {
            JobStatus::Queued => "queued",
            JobStatus::Running => "running",
            JobStatus::Encoding => "encoding",
            JobStatus::Done => "done",
            JobStatus::Cancelled => "cancelled",
            JobStatus::Failed(_) => "failed",
        }
    }

    pub fn active(&self) -> bool {
        matches!(self, JobStatus::Queued | JobStatus::Running | JobStatus::Encoding)
    }
}

/// One shot's place in a job.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub shot: String,
    pub first_frame: u64,
    pub frames: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub take: String,
    pub segments: Vec<Segment>,
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    pub out_dir: PathBuf,
    pub status: JobStatus,
    pub next_frame: u64,
    pub total_frames: u64,
    pub encode: bool,
    pub frames_waited_for_assets: u64,
    pub frames_rendered_while_loading: u64,
    /// Frames written after the most renders without two identical ones in a row.
    pub frames_unsettled: u64,
    /// The last render of the frame being settled: (frame, SHA-256 of its pixels), and how many renders.
    #[serde(skip)]
    pub settle: Option<(u64, String)>,
    #[serde(skip)]
    pub settle_tries: u32,
    /// Warm-up done for this run (the first frame must stay identical for a quiet spell first).
    #[serde(skip)]
    pub warmed: bool,
    /// Editor time when the settling render last changed.
    #[serde(skip)]
    pub settle_since: f64,
    #[serde(skip)]
    pub warm_started: Option<f64>,
    pub frame_sha256: Vec<String>,
    pub outputs: Vec<String>,
    pub warnings: Vec<String>,
}

pub const FRAME_PATTERN: &str = "frame_%05d.png";

pub fn frame_name(frame: u64) -> String {
    format!("frame_{frame:05}.png")
}

impl Job {
    pub fn new(id: String, take: String, shots: &[&Shot], fps: u32, size: [u32; 2], out_dir: PathBuf) -> Self {
        let clock = CinematicClock::new(fps);
        let mut segments = Vec::new();
        let mut at = 0;
        for s in shots {
            let n = clock.frames_for(s.duration());
            segments.push(Segment { shot: s.id.clone(), first_frame: at, frames: n });
            at += n;
        }
        Self {
            id,
            take,
            segments,
            fps: clock.fps,
            width: size[0],
            height: size[1],
            out_dir,
            status: JobStatus::Queued,
            next_frame: 0,
            total_frames: at,
            encode: true,
            frames_waited_for_assets: 0,
            frames_rendered_while_loading: 0,
            frames_unsettled: 0,
            settle: None,
            settle_tries: 0,
            warmed: false,
            settle_since: 0.0,
            warm_started: None,
            frame_sha256: Vec::new(),
            outputs: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// The shot and its local time (seconds) for a frame of the job.
    pub fn locate(&self, frame: u64) -> Option<(&str, f64)> {
        let seg = self.segments.iter().find(|s| frame >= s.first_frame && frame < s.first_frame + s.frames)?;
        let clock = CinematicClock::new(self.fps);
        Some((seg.shot.as_str(), clock.time_of(frame - seg.first_frame)))
    }

    pub fn frame_path(&self, frame: u64) -> PathBuf {
        self.out_dir.join(frame_name(frame))
    }

    pub fn progress(&self) -> f64 {
        if self.total_frames == 0 { 1.0 } else { self.next_frame as f64 / self.total_frames as f64 }
    }

    /// The first frame with no PNG on disk (where a resumed job starts again).
    pub fn first_missing(&self) -> u64 {
        (0..self.total_frames).find(|f| !self.frame_path(*f).is_file()).unwrap_or(self.total_frames)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RenderQueue {
    pub jobs: Vec<Job>,
    pub next_id: u64,
}

impl RenderQueue {
    pub fn new_id(&mut self) -> String {
        self.next_id += 1;
        format!("job{}", self.next_id)
    }

    pub fn push(&mut self, job: Job) -> String {
        let id = job.id.clone();
        self.jobs.push(job);
        id
    }

    pub fn get(&self, id: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }

    /// The job that should render now: a running one, else the oldest queued one (which becomes running).
    pub fn current(&mut self) -> Option<&mut Job> {
        let i = self
            .jobs
            .iter()
            .position(|j| matches!(j.status, JobStatus::Running | JobStatus::Encoding))
            .or_else(|| self.jobs.iter().position(|j| j.status == JobStatus::Queued))?;
        let j = &mut self.jobs[i];
        if j.status == JobStatus::Queued {
            j.status = JobStatus::Running;
        }
        Some(j)
    }

    pub fn busy(&self) -> bool {
        self.jobs.iter().any(|j| j.status.active())
    }

    pub fn cancel(&mut self, id: &str) -> Result<(), String> {
        let j = self.get_mut(id).ok_or(format!("no render job {id}"))?;
        if !j.status.active() {
            return Err(format!("{id} is {} already", j.status.id()));
        }
        j.status = JobStatus::Cancelled;
        Ok(())
    }

    /// Queues a cancelled or failed job again from its first missing frame.
    pub fn resume(&mut self, id: &str) -> Result<u64, String> {
        let j = self.get_mut(id).ok_or(format!("no render job {id}"))?;
        if j.status.active() {
            return Err(format!("{id} is still {}", j.status.id()));
        }
        if j.status == JobStatus::Done {
            return Err(format!("{id} is done"));
        }
        let from = j.first_missing();
        j.next_frame = from;
        j.frame_sha256.truncate(from as usize);
        j.settle = None;
        j.settle_tries = 0;
        j.warmed = false;
        j.warm_started = None;
        j.status = JobStatus::Queued;
        Ok(from)
    }
}

/// Makes a folder name safe.
pub fn safe_name(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if t.is_empty() { "take".into() } else { t }
}

pub fn is_under(path: &Path, root: &Path) -> bool {
    path.starts_with(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::Keyframe;

    fn shot(id: &str, d: f64) -> Shot {
        let mut s = Shot::new(id, id);
        s.keyframes = vec![Keyframe::default(), Keyframe { time: d, ..Keyframe::default() }];
        s
    }

    #[test]
    fn timeline_cancel_resume() {
        let a = shot("a", 1.0);
        let b = shot("b", 0.5);
        let dir = std::env::temp_dir().join(format!("hp-cine-q-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut q = RenderQueue::default();
        let id = q.new_id();
        let job = Job::new(id.clone(), "t".into(), &[&a, &b], 24, [64, 36], dir.clone());
        assert_eq!(job.total_frames, 25 + 13);
        assert_eq!(job.locate(24), Some(("a", 1.0)));
        assert_eq!(job.locate(25), Some(("b", 0.0)));
        assert_eq!(job.locate(37), Some(("b", 0.5)));
        assert_eq!(job.locate(38), None);
        q.push(job);
        assert!(q.busy());
        let j = q.current().unwrap();
        assert_eq!(j.status, JobStatus::Running);
        for f in 0..5 {
            std::fs::write(j.frame_path(f), b"x").unwrap();
            j.frame_sha256.push(String::new());
            j.next_frame = f + 1;
        }
        q.cancel(&id).unwrap();
        assert!(q.cancel(&id).is_err());
        std::fs::remove_file(dir.join(frame_name(3))).unwrap();
        assert_eq!(q.resume(&id).unwrap(), 3);
        let j = q.get(&id).unwrap();
        assert_eq!((j.next_frame, j.frame_sha256.len(), j.status.clone()), (3, 3, JobStatus::Queued));
        assert!(q.resume(&id).is_err());
        let _ = std::fs::remove_dir_all(dir);
        assert_eq!(safe_name("a b/c"), "a_b_c");
    }
}
