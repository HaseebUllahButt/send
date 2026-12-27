//! Holds the state of a recording. Every call returns at once; the work is on the studio's own thread.

use crate::{DrawnFace, Event, Settings, Target};
use std::path::PathBuf;

pub struct Studio;

impl Studio {
    pub fn new(_on_event: impl Fn(Event) + Send + Sync + 'static) -> Studio {
        Studio
    }
    /// Get GStreamer and the encoder ready in the background.
    pub fn warm(&self) {}
    /// An id from `cameras()`. None closes the camera.
    pub fn camera(&self, _id: Option<String>) {}
    /// An id from `microphones()`, or "default". None records no voice.
    pub fn microphone(&self, _id: Option<String>, _system_sound: bool) {}
    pub fn mute(&self, _on: bool) {}
    /// Open the screen and make a take. `Armed` follows.
    pub fn arm(&self, _settings: Settings, _target: Target) {}
    /// Record from the held point.
    pub fn go(&self) {}
    pub fn hold(&self) {}
    /// Cut this many seconds back, then hold. A second call before `go` goes back further.
    pub fn rewind(&self, _seconds: f64) {}
    pub fn rewind_to(&self, _at: f64) {}
    /// Bring back what the last rewind took away, then hold.
    pub fn undo(&self) {}
    pub fn mark(&self) {}
    /// Keep this take as an earlier take and hold at the start of a new one.
    pub fn retry(&self) {}
    pub fn finish(&self) {}
    pub fn discard(&self) {}
    pub fn face(&self, _face: Option<DrawnFace>) {}
    pub fn seconds(&self) -> f64 {
        0.0
    }
    pub fn can_undo(&self) -> bool {
        false
    }
    pub fn markers(&self) -> Vec<f64> {
        Vec::new()
    }
    /// The size of the video, once `Armed` came.
    pub fn size(&self) -> Option<(u32, u32)> {
        None
    }
    /// Save only `start` to `end`, as "<name> trimmed.mp4" beside the full video. `Saved` follows.
    pub fn trim(&self, _take: PathBuf, _start: f64, _end: f64) {}
    /// Make a video of an earlier take.
    pub fn save_take(&self, _take: PathBuf) {}
}
