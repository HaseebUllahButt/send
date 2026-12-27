//! Records the screen, the face and the voice. `Studio` is the front door.

mod studio;

pub use send_core::{Settings, TakeInfo};
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub use studio::Studio;

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

/// A picture, BGRA. From the camera it is a square.
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub data: Vec<u8>,
}

/// Where to draw the face in a recording of one window, in pixels of the video (see `Studio::size`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnFace {
    pub x: i32,
    pub y: i32,
    pub size: u32,
    /// Corner radius. Half of the size makes a circle.
    pub radius: f64,
    pub mirror: bool,
}

#[derive(Clone, Debug)]
pub enum Target {
    /// The name of the monitor. Empty means the first one.
    Monitor(String),
    /// The id from `windows()`. Not used when the desktop shows its own picker.
    Window(String),
    /// Left, top, right, bottom as parts of the monitor, 0 to 1.
    Area { monitor: String, area: [f64; 4] },
}

#[derive(Clone, Debug)]
pub struct Saved {
    pub path: PathBuf,
    pub seconds: f64,
    pub bytes: u64,
    pub take: PathBuf,
}

/// These come from the studio's own threads, never from the caller's thread.
pub enum Event {
    /// A new picture from the camera. Keep only the newest.
    Camera(Arc<Frame>),
    CameraLost(String),
    /// How loud the microphone is, 0 to 1. About 20 a second.
    Level(f32),
    SoundLost(String),
    /// The screen, the encoder and the take are ready. Nothing is recorded yet.
    Armed,
    Recording,
    /// Paused, or waiting for `go` after a rewind or a retry.
    Held,
    Saving,
    Saved(Saved),
    Discarded,
    /// The person closed the screen picker.
    Cancelled,
    /// In plain words. The recording did not start, or could not be saved.
    Failed(String),
    /// In plain words. The recording goes on or is only held.
    Notice(String),
    /// The desktop gave a permission to keep in `Settings::restore`: (kind, value).
    Restore(String, String),
}

pub fn cameras() -> Vec<Device> {
    Vec::new()
}

pub fn microphones() -> Vec<Device> {
    Vec::new()
}

/// The windows that can be recorded. Empty when the desktop shows its own picker.
pub fn windows() -> Vec<Device> {
    Vec::new()
}

/// Takes that were kept but have no video, newest first. `folder` is `Settings::takes_folder`.
pub fn earlier_takes(folder: &Path) -> Vec<TakeInfo> {
    let takes = send_core::Take::every(folder);
    takes.iter().rev().filter(|t| t.data.state == "parked").map(|t| t.info()).collect()
}

/// The finished card is closed. If the video exists, its pieces are not needed any more.
pub fn release(take: &Path) {
    if let Ok(take) = send_core::Take::open(take)
        && take.data.state == "saved"
        && take.data.saved.as_ref().is_some_and(|p| p.exists())
    {
        take.delete();
    }
}

/// Save what a crash left behind. Returns the new videos. Call it on a worker, before the first `arm`.
pub fn recover(_settings: &Settings) -> Vec<PathBuf> {
    Vec::new()
}

/// A picture from a video, at most this high.
pub fn still(_path: &Path, _at: f64, _height: u32) -> Option<Frame> {
    None
}
