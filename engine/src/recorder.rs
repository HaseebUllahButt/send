//! One piece of a recording, from start to a file that plays.
//!
//! The recorder keeps its own timeline. The screen, the microphone and the face each
//! arrive when they arrive. The recorder takes the newest picture at each tick and puts
//! each piece of sound where it belongs. A pause is simply time that is not on the
//! timeline, so it leaves no gap and cannot push sound and picture apart.

use crate::encoder::{self, Encoder};
use crate::face::Bubble;
use crate::pipe::{Gate, Pipeline, Result, Said, now};
use crate::sound;
use gst::prelude::*;
use send_core::Timeline;
use send_core::budget::{budget_kbps, quality_kbps};
use send_core::sound::{FADE, FRAME, RATE, fade_in, fade_out};
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// The newest picture of the screen.
pub type Latest = Arc<Mutex<Option<gst::Buffer>>>;

pub enum Trouble {
    /// The file reached its limit.
    Full,
    Broke(String),
}

pub struct Plan {
    pub path: PathBuf,
    pub size: (u32, u32),
    pub fps: u32,
    pub quality: String,
    pub limit_mb: f64,
    /// Planned length in seconds.
    pub planned: f64,
    /// How much later the voice arrives than the picture, in seconds.
    pub delay: f64,
    /// Seconds and bytes that earlier pieces of this take already hold.
    pub before: (f64, u64),
    pub encoder: &'static Encoder,
}

struct Voice {
    file: File,
    samples: usize, // on the timeline so far
    sent: usize,    // and how much of that has left for the file
    tail: Vec<u8>,  // the last 5 ms, held back so a cut can fade them out
    risen: usize,
    part: Option<usize>,
}

pub struct Inner {
    plan: Plan,
    screen: Latest,
    bubble: Option<Bubble>,
    pub timeline: Mutex<Timeline>,
    voice: Mutex<Voice>,
    pub frames: AtomicU64,
    pub dropped: AtomicU64,
    closing: AtomicBool,
    failed: Mutex<Option<String>>,
    finished: Gate,
    pipeline: Pipeline,
    video: gst_app::AppSrc,
    audio: gst_app::AppSrc,
    trouble: Box<dyn Fn(Trouble) + Send + Sync>,
}

pub struct Recorder {
    pub inner: Arc<Inner>,
    thread: Option<JoinHandle<()>>,
}

fn time(count: u64, per_second: u64) -> gst::ClockTime {
    gst::ClockTime::from_nseconds((count as u128 * 1_000_000_000 / per_second as u128) as u64)
}

impl Recorder {
    /// Gets everything ready. Nothing is recorded until `begin`.
    pub fn new(
        plan: Plan,
        screen: Latest,
        bubble: Option<Bubble>,
        trouble: impl Fn(Trouble) + Send + Sync + 'static,
    ) -> Result<Recorder> {
        let ((width, height), fps) = (plan.size, plan.fps);
        let top = quality_kbps(&plan.quality, width, height, fps);
        let kbps = budget_kbps(top, plan.limit_mb * 1e6, plan.before.1 as f64, plan.before.0, plan.planned);
        let picture = format!(
            "video/x-raw,format=NV12,width={width},height={height},framerate={fps}/1,pixel-aspect-ratio=1/1,\
             colorimetry=bt709,interlace-mode=progressive"
        );
        let mix = if bubble.is_some() {
            format!("compositor name=face background=black ! {picture} ! ")
        } else {
            String::new()
        };
        // A part of the file is closed at each key picture, every two seconds. A shorter time for parts
        // would sometimes close one right before a key picture, and a file with that loses frames after a crash.
        let mut text = format!(
            "appsrc name=video format=time is-live=false max-bytes=0 caps=\"{picture}\" ! \
             queue max-size-buffers=8 max-size-bytes=0 max-size-time=0 ! {mix}videoconvert ! {} ! \
             h264parse ! video/x-h264,stream-format=avc,alignment=au ! queue ! mux. \
             appsrc name=audio format=time is-live=false max-bytes=0 caps=\"{}\" ! \
             queue max-size-time=3000000000 max-size-bytes=0 max-size-buffers=0 ! audioconvert ! {} ! \
             aacparse ! queue ! mux. \
             mp4mux name=mux fragment-duration=5000 fragment-mode=first-moov-then-finalise ! \
             filesink name=file async=false buffer-mode=unbuffered",
            plan.encoder.text(kbps, fps * 2),
            sound::caps(),
            encoder::audio()?,
        );
        if bubble.is_some() {
            text += " appsrc name=bubble format=time is-live=false max-bytes=0 ! face.";
        }
        if let Some(folder) = plan.path.parent() {
            fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        let file = File::create(plan.path.with_extension("pcm")).map_err(|e| e.to_string())?;
        let me: Arc<Mutex<std::sync::Weak<Inner>>> = Arc::default();
        let to = me.clone();
        let pipeline = Pipeline::new(&text, move |said| {
            let Some(inner) = to.lock().unwrap().upgrade() else { return };
            match said {
                Said::Error(text) => {
                    *inner.failed.lock().unwrap() = Some(text.clone());
                    inner.finished.set(true);
                    (inner.trouble)(Trouble::Broke(text));
                }
                Said::End => inner.finished.set(true),
                Said::Element(_) => {}
            }
        })?;
        pipeline.get("file").set_property("location", plan.path.to_string_lossy().as_ref());
        let inner = Arc::new(Inner {
            video: pipeline.source("video"),
            audio: pipeline.source("audio"),
            bubble: bubble.map(|b| b.connect(&pipeline, fps)),
            plan,
            screen,
            timeline: Mutex::default(),
            voice: Mutex::new(Voice { file, samples: 0, sent: 0, tail: Vec::new(), risen: FADE, part: None }),
            frames: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            closing: AtomicBool::new(false),
            failed: Mutex::new(None),
            finished: Gate::default(),
            pipeline,
            trouble: Box::new(trouble),
        });
        *me.lock().unwrap() = Arc::downgrade(&inner);
        inner.pipeline.play()?;
        Ok(Recorder { inner, thread: None })
    }

    pub fn begun(&self) -> bool {
        self.thread.is_some()
    }

    /// Record from now on, for the first time or after a pause.
    pub fn begin(&mut self) {
        self.inner.timeline.lock().unwrap().begin(now());
        if self.thread.is_none() {
            let inner = self.inner.clone();
            self.thread = Some(thread::spawn(move || inner.tick()));
        }
    }

    pub fn pause(&self, at: f64) {
        self.inner.timeline.lock().unwrap().end(at);
    }

    /// Finish the file. Gives the number of frames, and the error when it broke on the way.
    pub fn stop(mut self) -> (u64, Option<String>) {
        let inner = &self.inner;
        self.pause(now());
        // The last words are still on their way.
        let (length, limit) = (inner.length(), Duration::from_secs_f64(0.12 + inner.plan.delay.max(0.0)));
        let paused = Instant::now();
        while (inner.voice.lock().unwrap().samples as f64) < length * RATE as f64 - 1.0 && paused.elapsed() < limit {
            thread::sleep(Duration::from_millis(5));
        }
        inner.closing.store(true, SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if inner.failed.lock().unwrap().is_none() {
            let length = inner.length();
            {
                let mut voice = inner.voice.lock().unwrap();
                inner.silence_until(&mut voice, length);
                inner.end_of_part(&mut voice, false);
            }
            while inner.frames.load(SeqCst) < (length * inner.plan.fps as f64).round() as u64 {
                if !inner.push_frame() {
                    break;
                }
            }
            let _ = inner.video.end_of_stream();
            let _ = inner.audio.end_of_stream();
            if let Some(bubble) = &inner.bubble {
                bubble.end();
            }
            if !inner.finished.wait(Duration::from_secs(20)) {
                inner.failed.lock().unwrap().get_or_insert("The file did not close in time.".into());
            }
        }
        inner.pipeline.stop(Duration::from_secs(2));
        (inner.frames.load(SeqCst), inner.failed.lock().unwrap().clone())
    }

    /// Close at once, for a piece that is not wanted.
    pub fn abandon(mut self) {
        self.inner.closing.store(true, SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.inner.pipeline.stop(Duration::from_secs(2));
        let _ = fs::remove_file(&self.inner.plan.path);
        let _ = fs::remove_file(self.inner.plan.path.with_extension("pcm"));
    }
}

impl Inner {
    fn length(&self) -> f64 {
        self.timeline.lock().unwrap().length(now())
    }

    // Picture

    fn tick(&self) {
        let fps = self.plan.fps as f64;
        let limit = self.plan.limit_mb * 1e6;
        let top = quality_kbps(&self.plan.quality, self.plan.size.0, self.plan.size.1, self.plan.fps);
        let mut kbps = budget_kbps(top, limit, self.plan.before.1 as f64, self.plan.before.0, self.plan.planned);
        let mut checked = 0.0;
        while !self.closing.load(SeqCst) {
            let (length, running) = {
                let line = self.timeline.lock().unwrap();
                (line.length(now()), line.running())
            };
            let frames = self.frames.load(SeqCst) as f64;
            if length < frames / fps || (!running && frames >= length * fps) {
                thread::sleep(Duration::from_millis(if running { 4 } else { 15 }));
                continue;
            }
            if self.failed.lock().unwrap().is_some() {
                return;
            }
            if self.video.current_level_buffers() > self.plan.fps as u64 * 2 {
                // This computer cannot keep up, so skip this frame.
                self.frames.fetch_add(1, SeqCst);
                self.dropped.fetch_add(1, SeqCst);
            } else if !self.push_frame() {
                thread::sleep(Duration::from_millis(4));
            }
            {
                let mut voice = self.voice.lock().unwrap();
                if length - voice.samples as f64 / RATE as f64 > 1.3 {
                    self.silence_until(&mut voice, length - 0.4); // the microphone stopped sending
                }
            }
            if limit > 0.0 && length - checked >= 1.0 {
                checked = length;
                let written = (fs::metadata(&self.plan.path).map_or(0, |m| m.len()) + self.plan.before.1) as f64;
                if written > limit * 0.985 {
                    self.timeline.lock().unwrap().end(now());
                    (self.trouble)(Trouble::Full);
                    continue;
                }
                let next = budget_kbps(top, limit, written, length + self.plan.before.0, self.plan.planned);
                if next.abs_diff(kbps) as f64 > kbps as f64 * 0.12 {
                    kbps = next;
                    self.pipeline.get("enc").set_property("bitrate", self.plan.encoder.bitrate(kbps));
                }
            }
        }
    }

    fn push_frame(&self) -> bool {
        let Some(latest) = self.screen.lock().unwrap().clone() else { return false };
        let flags = gst::BufferCopyFlags::MEMORY | gst::BufferCopyFlags::META;
        let Ok(mut frame) = latest.copy_region(flags, ..) else { return false };
        let (count, fps) = (self.frames.load(SeqCst), self.plan.fps as u64);
        let (at, long) = (time(count, fps), time(1, fps));
        {
            let frame = frame.get_mut().expect("a new buffer");
            frame.set_pts(at);
            frame.set_dts(at);
            frame.set_duration(long);
        }
        if let Some(bubble) = &self.bubble {
            bubble.push(at, long);
        }
        let _ = self.video.push_buffer(frame);
        self.frames.fetch_add(1, SeqCst);
        true
    }

    // Sound

    /// Put a piece of sound on the timeline. Leaves out what fell in a pause.
    pub fn add_sound(&self, start: f64, data: &[u8]) {
        if self.closing.load(SeqCst) {
            return;
        }
        let rate = RATE as f64;
        let start = start + self.plan.delay;
        let count = (data.len() / FRAME) as f64;
        let mut voice = self.voice.lock().unwrap();
        let parts = self.timeline.lock().unwrap().parts.clone();
        for (index, part) in parts.iter().enumerate() {
            let mut first = ((part.start - start) * rate).round().max(0.0);
            let last = part.end.map_or(count, |end| ((end - start) * rate).round().min(count));
            if last <= first {
                continue;
            }
            let place = ((part.before + start + first / rate - part.start) * rate).round();
            let gap = place - voice.samples as f64;
            let new_part = voice.part != Some(index);
            if new_part && voice.part.is_some() {
                self.end_of_part(&mut voice, true);
            }
            // Inside one part, a few milliseconds of jitter is not a gap.
            if new_part || gap.abs() > rate / 50.0 {
                if gap > 0.0 {
                    self.push_silence(&mut voice, gap as usize);
                } else if gap < 0.0 {
                    self.end_of_part(&mut voice, true);
                    first -= gap;
                }
                voice.part = Some(index);
            }
            if last > first {
                self.push_sound(&mut voice, data[first as usize * FRAME..last as usize * FRAME].to_vec());
            }
        }
    }

    fn silence_until(&self, voice: &mut Voice, length: f64) {
        let gap = (length * RATE as f64).round() as i64 - voice.samples as i64;
        if gap > 0 {
            self.push_silence(voice, gap as usize);
        }
    }

    fn push_silence(&self, voice: &mut Voice, count: usize) {
        self.end_of_part(voice, true);
        voice.samples += count;
        self.send_sound(voice, vec![0; count * FRAME]);
    }

    fn push_sound(&self, voice: &mut Voice, mut data: Vec<u8>) {
        let count = data.len() / FRAME;
        voice.samples += count;
        if voice.risen < FADE {
            fade_in(&mut data, voice.risen);
            voice.risen += count;
        }
        let mut ready = std::mem::take(&mut voice.tail);
        ready.append(&mut data);
        voice.tail = ready.split_off(ready.len().saturating_sub(FADE * FRAME));
        self.send_sound(voice, ready);
    }

    /// Send what was held back. At a cut (soft) it fades out, and the next sound fades in: no click.
    fn end_of_part(&self, voice: &mut Voice, soft: bool) {
        let mut tail = std::mem::take(&mut voice.tail);
        if soft {
            fade_out(&mut tail);
        }
        voice.risen = if soft { 0 } else { FADE };
        self.send_sound(voice, tail);
    }

    fn send_sound(&self, voice: &mut Voice, data: Vec<u8>) {
        let count = data.len() / FRAME;
        if count == 0 {
            return;
        }
        let _ = voice.file.write_all(&data);
        let mut buffer = gst::Buffer::from_slice(data);
        {
            let buffer = buffer.get_mut().expect("a new buffer");
            buffer.set_pts(time(voice.sent as u64, RATE as u64));
            buffer.set_dts(time(voice.sent as u64, RATE as u64));
            buffer.set_duration(time(count as u64, RATE as u64));
        }
        voice.sent += count;
        let _ = self.audio.push_buffer(buffer);
    }
}
