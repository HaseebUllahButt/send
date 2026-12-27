//! Makes the finished file from the pieces of a take. Joining copies the picture as it is, with
//! no second encode, and joins the plain sound to the exact sample. That is why a join has no
//! black frame, no click and no drift. It encodes again only for a trimmed start or a file over its limit.

use crate::encoder;
use crate::pipe::{Gate, Pipeline, Result, Said};
use crate::{Frame, Settings, sound};
use gst::prelude::*;
use send_core::budget::{fit_kbps, quality_kbps};
use send_core::sound::{FRAME, RATE, fade_in, fade_out};
use send_core::{Part, Take};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Write the finished MP4.
pub fn render(take: &Take, path: &Path, start: f64, end: Option<f64>, hardware: bool) -> Result<()> {
    let words = |e: std::io::Error| format!("{e}");
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(words)?;
    }
    let ready = path.with_file_name(format!(".{}.tmp.mp4", path.file_stem().unwrap_or_default().to_string_lossy()));
    let parts = take.plan(start, end);
    if parts.is_empty() {
        return Err("There is nothing to save.".into());
    }
    let limit = take.data.limit_mb * 1e6;
    let fits = |ready: &Path| limit <= 0.0 || fs::metadata(ready).is_ok_and(|m| m.len() as f64 <= limit);
    let work = || {
        if parts.iter().all(|p| p.begin == 0) && same_header(&parts)? {
            write(take, &ready, &parts, None)?;
            if fits(&ready) {
                return Ok(());
            }
        }
        let encoder = encoder::choose(hardware)?;
        let frames: u64 = parts.iter().map(|p| p.end.unwrap_or(take.frames()).saturating_sub(p.begin)).sum();
        let (width, height) = take.data.size;
        let top = quality_kbps(&take.data.quality, width, height, take.data.fps);
        let mut kbps = fit_kbps(top, limit, frames as f64 / take.data.fps as f64);
        for _ in 0..3 {
            write(take, &ready, &parts, Some(&encoder.text(kbps, take.data.fps * 2)))?;
            if fits(&ready) {
                break;
            }
            let size = fs::metadata(&ready).map_or(1, |m| m.len()) as f64;
            kbps = (kbps as f64 * limit * 0.9 / size) as u32;
        }
        Ok(())
    };
    let done = work().and_then(|()| fs::rename(&ready, path).map_err(words));
    let _ = fs::remove_file(&ready);
    done
}

/// Encoded pieces can be joined only when the encoder gave them the same header.
fn same_header(parts: &[Part]) -> Result<bool> {
    if parts.len() == 1 {
        return Ok(true);
    }
    let mut first: Option<Vec<u8>> = None;
    for part in parts {
        let mut header = None;
        read(&part.file, true, 30, Some(1), |_, caps, _| {
            let data = caps.structure(0).and_then(|s| s.get::<gst::Buffer>("codec_data").ok());
            header = data.and_then(|b| b.map_readable().ok().map(|m| m.to_vec()));
            Ok(())
        })?;
        match (&first, header) {
            (_, None) => return Ok(false),
            (None, header) => first = header,
            (Some(first), Some(header)) if *first != header => return Ok(false),
            _ => {}
        }
    }
    Ok(true)
}

fn write(take: &Take, path: &Path, parts: &[Part], encode: Option<&str>) -> Result<()> {
    let fps = take.data.fps as u64;
    let copy = encode.is_none();
    let video = encode.map_or("h264parse".into(), |text| format!("videoconvert ! {text} ! h264parse"));
    let done = Arc::new(Gate::default());
    let tell = done.clone();
    let out = Pipeline::new(
        &format!(
            "appsrc name=video format=time block=true max-buffers=120 max-bytes=0 ! queue ! {video} ! \
             video/x-h264,stream-format=avc,alignment=au ! queue ! mux. \
             appsrc name=audio format=time block=true max-bytes=4000000 caps=\"{}\" ! audioconvert ! {} ! aacparse ! \
             queue max-size-time=5000000000 max-size-bytes=0 max-size-buffers=0 ! mux. \
             mp4mux name=mux faststart=true ! filesink name=file",
            sound::caps(),
            encoder::audio()?,
        ),
        move |said| {
            if !matches!(said, Said::Element(_)) {
                tell.set(true);
            }
        },
    )?;
    out.get("file").set_property("location", path.to_string_lossy().as_ref());
    out.get("mux").set_property("faststart-file", take.folder.join("faststart.tmp").to_string_lossy().as_ref());
    let (video, audio) = (out.source("video"), out.source("audio"));
    let step = RATE / fps as usize * FRAME;
    let mut count = 0u64; // frames of time in the file so far
    let fill = |count: &mut u64| -> Result<()> {
        out.play()?;
        for (index, part) in parts.iter().enumerate() {
            let mut voice = File::open(part.file.with_extension("pcm")).ok();
            if let Some(voice) = &mut voice {
                let _ = voice.seek(SeekFrom::Start(part.begin * step as u64));
            }
            let start = *count;
            // Sound up to this frame of the file.
            let mut speak = |count: &mut u64, until: u64| -> Result<()> {
                while *count < until {
                    let mut data = vec![0; step];
                    if let Some(voice) = &mut voice {
                        fill_from(voice, &mut data);
                    }
                    if *count == start && index > 0 {
                        fade_in(&mut data, 0);
                    }
                    if part.end == Some(part.begin + *count - start + 1) && index + 1 < parts.len() {
                        fade_out(&mut data);
                    }
                    let mut heard = gst::Buffer::from_slice(data);
                    stamp(&mut heard, *count, fps);
                    audio.push_buffer(heard).map_err(|_| broken(&out))?;
                    *count += 1;
                }
                Ok(())
            };
            // A frame keeps its own place, so a frame that was skipped while recording moves nothing.
            read(&part.file, copy, fps, part.end, |frame, caps, place| {
                if place < part.begin {
                    return Ok(());
                }
                let place = start + place - part.begin;
                if video.caps().is_none() {
                    video.set_caps(Some(caps));
                }
                let flags = gst::BufferCopyFlags::MEMORY | gst::BufferCopyFlags::FLAGS;
                let mut fresh = frame.copy_region(flags, ..).map_err(|e| e.to_string())?;
                stamp(&mut fresh, place, fps);
                video.push_buffer(fresh).map_err(|_| broken(&out))?;
                speak(count, place + 1)?;
                out.error().map_or(Ok(()), Err)
            })?;
            if let Some(end) = part.end {
                speak(count, start + end - part.begin)?;
            }
        }
        if *count == 0 {
            return Err("There is no picture in this take.".into());
        }
        let _ = video.end_of_stream();
        let _ = audio.end_of_stream();
        let ended = done.wait(Duration::from_secs(120));
        match out.error() {
            Some(error) => Err(error),
            None if !ended => Err("The file did not close in time.".into()),
            None => Ok(()),
        }
    };
    let result = fill(&mut count);
    out.stop(Duration::from_secs(2));
    result
}

fn broken(out: &Pipeline) -> String {
    out.error().unwrap_or_else(|| "The file could not be written.".into())
}

fn stamp(buffer: &mut gst::Buffer, count: u64, fps: u64) {
    let time = |n: u64| gst::ClockTime::from_nseconds(n * 1_000_000_000 / fps);
    let buffer = buffer.make_mut();
    buffer.set_pts(time(count));
    buffer.set_dts(time(count));
    buffer.set_duration(time(1));
}

/// Read what is there. The rest stays silent.
fn fill_from(file: &mut File, data: &mut [u8]) {
    let mut at = 0;
    while at < data.len() {
        match file.read(&mut data[at..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => at += n,
        }
    }
}

/// Calls `each` with every frame of a piece and its place, up to `end`. `copy` gives the encoded frames.
fn read(
    file: &Path,
    copy: bool,
    fps: u64,
    end: Option<u64>,
    mut each: impl FnMut(&gst::BufferRef, &gst::Caps, u64) -> Result<()>,
) -> Result<()> {
    let how = if copy {
        "video/x-h264,stream-format=avc,alignment=au"
    } else {
        "decodebin ! videoconvert ! video/x-raw,format=NV12"
    };
    let job = Pipeline::new(
        &format!(
            "filesrc name=in ! qtdemux name=d d.video_0 ! queue ! h264parse ! {how} ! \
             appsink name=out sync=false max-buffers=30 enable-last-sample=false"
        ),
        |_| {},
    )?;
    job.get("in").set_property("location", file.to_string_lossy().as_ref());
    let sink = job.sink("out");
    let mut go = || {
        job.play()?;
        let (mut first, mut heard) = (None, Instant::now());
        loop {
            if let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(200)) {
                let (Some(buffer), Some(caps)) = (sample.buffer(), sample.caps_owned()) else { continue };
                let at = buffer.pts().map_or(0, |t| t.nseconds());
                let place = at.saturating_sub(*first.get_or_insert(at));
                let place = (place * fps + 500_000_000) / 1_000_000_000;
                if end.is_some_and(|end| place >= end) {
                    break;
                }
                each(buffer, &caps, place)?;
                heard = Instant::now();
            } else if sink.is_eos() || job.error().is_some() {
                break;
            } else if heard.elapsed() > Duration::from_secs(10) {
                return Err("A piece of the recording could not be read.".into());
            }
        }
        Ok(())
    };
    let result = go();
    job.stop(Duration::from_secs(2));
    result
}

/// Save what a crash left behind. Returns the new videos. Call it on a worker, before the first `arm`.
pub fn recover(settings: &Settings) -> Vec<PathBuf> {
    let mut saved = Vec::new();
    for mut take in Take::every(&settings.takes_folder()) {
        take.mend();
        match take.data.state.as_str() {
            "saved" if take.data.saved.as_ref().is_some_and(|p| p.exists()) => take.delete(),
            "recording" if take.plan(0.0, None).is_empty() => take.delete(),
            "recording" => {
                let name = take.folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let path = settings.save_folder().join(format!("Demo {name} (recovered).mp4"));
                match render(&take, &path, 0.0, None, settings.hardware) {
                    Ok(()) => {
                        saved.push(path);
                        take.delete();
                    }
                    Err(error) => {
                        eprintln!("send: the take {name} could not be saved: {error}");
                        take.data.state = "parked".into();
                        let _ = take.save();
                    }
                }
            }
            "saved" => {
                take.data.state = "parked".into();
                let _ = take.save();
            }
            _ => {}
        }
    }
    saved
}

/// A picture from a video, at most this high.
pub fn still(path: &Path, at: f64, height: u32) -> Option<Frame> {
    let job = Pipeline::new(
        &format!(
            "filesrc name=in ! decodebin ! videoconvertscale ! \
             video/x-raw,format=BGRA,height=[2,{height}],pixel-aspect-ratio=1/1 ! \
             appsink name=out sync=false max-buffers=1"
        ),
        |_| {},
    )
    .ok()?;
    job.get("in").set_property("location", path.to_string_lossy().as_ref());
    let wait = gst::ClockTime::from_seconds(5);
    let frame = (|| {
        job.gst.set_state(gst::State::Paused).ok()?;
        job.gst.state(wait).0.ok()?;
        if at > 0.0 {
            let to = gst::ClockTime::from_nseconds((at * 1e9) as u64);
            job.gst.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, to).ok()?;
            job.gst.state(wait).0.ok()?;
        }
        frame_of(&job.sink("out").try_pull_preroll(wait)?)
    })();
    job.stop(Duration::from_secs(1));
    frame
}

/// A BGRA sample as a plain picture.
pub fn frame_of(sample: &gst::Sample) -> Option<Frame> {
    let shape = sample.caps()?.structure(0)?;
    let (width, height) = (shape.get::<i32>("width").ok()? as u32, shape.get::<i32>("height").ok()? as u32);
    let data = sample.buffer()?.map_readable().ok()?.to_vec();
    (data.len() >= (width * height * 4) as usize).then_some(Frame { width, height, stride: width as usize * 4, data })
}
