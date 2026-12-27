//! Microphone and computer sound, mixed into one track.

use crate::pipe::{Pipeline, Result, Said, seconds};
use gst::prelude::*;
use send_core::sound::RATE;
use std::env;
use std::sync::OnceLock;
use std::time::Duration;

pub fn caps() -> String {
    format!("audio/x-raw,format=S16LE,rate={RATE},channels=2,layout=interleaved")
}

pub fn fake() -> bool {
    env::var("SEND_FAKE").is_ok_and(|v| v.contains("mic"))
}

pub struct Sound {
    pipeline: Pipeline,
}

impl Sound {
    /// `sink` gets the clock time and the samples of each piece of sound.
    /// `level` gets how loud the microphone is, 0 to 1, each 50 ms.
    pub fn open(
        mic: Option<&str>,
        system: bool,
        muted: bool,
        sink: impl Fn(f64, &[u8]) + Send + Sync + 'static,
        level: impl Fn(f32) + Send + Sync + 'static,
        lost: impl Fn(String) + Send + Sync + 'static,
    ) -> Result<Sound> {
        let caps = caps();
        let pulse = "buffer-time=80000 latency-time=10000 client-name=\"Send\"";
        let mut text = format!(
            "audiomixer name=mix latency=30000000 ! {caps} ! \
             appsink name=out sync=false max-buffers=200 enable-last-sample=false"
        );
        if let Some(mic) = mic {
            let source = if fake() {
                env::var("SEND_FAKE_MIC")
                    .unwrap_or_else(|_| "audiotestsrc is-live=true wave=sine freq=440 volume=0.3".into())
            } else if cfg!(target_os = "macos") {
                // A number, or nothing for the one that the Mac uses.
                mic.parse::<u32>().map_or("osxaudiosrc".into(), |number| format!("osxaudiosrc device={number}"))
            } else if mic == "default" || mic.is_empty() {
                format!("pulsesrc {pulse}")
            } else {
                format!("pulsesrc device=\"{}\" {pulse}", mic.replace(['"', '\\'], ""))
            };
            text += &format!(
                " {source} ! audioconvert ! audioresample ! {caps} ! volume name=mute mute={muted} ! \
                 level name=level interval=50000000 post-messages=true ! queue ! mix."
            );
        }
        // A Mac gives no app the sound of the computer.
        if system && !cfg!(target_os = "macos") {
            let source = if fake() {
                "audiotestsrc is-live=true wave=sine freq=1000 volume=0.2".into()
            } else {
                format!("pulsesrc device=@DEFAULT_MONITOR@ {pulse}")
            };
            text += &format!(" {source} ! audioconvert ! audioresample ! {caps} ! queue ! mix.");
        }
        let pipeline = Pipeline::new(&text, move |said| match said {
            Said::Error(text) => lost(text),
            Said::Element(told) if told.name() == "level" => {
                if let Some(loud) = loudest(&told) {
                    level(loud);
                }
            }
            _ => {}
        })?;
        let line = pipeline.gst.downgrade();
        let base = OnceLock::new();
        pipeline.on_sample(move |sample| {
            let (Some(buffer), Some(line)) = (sample.buffer(), line.upgrade()) else { return };
            let base = *base.get_or_init(|| line.base_time().map_or(0.0, seconds));
            if let (Some(at), Ok(data)) = (buffer.pts(), buffer.map_readable()) {
                sink(seconds(at) + base, &data);
            }
        });
        pipeline.play()?;
        Ok(Sound { pipeline })
    }

    pub fn mute(&self, on: bool) {
        if let Some(part) = self.pipeline.gst.by_name("mute") {
            part.set_property("mute", on);
        }
    }

    pub fn close(self) {
        self.pipeline.stop(Duration::from_secs(1));
    }
}

fn loudest(told: &gst::StructureRef) -> Option<f32> {
    let peaks = told.get::<glib::ValueArray>("peak").ok()?;
    let top = peaks.iter().filter_map(|v| v.get::<f64>().ok()).fold(f64::NEG_INFINITY, f64::max);
    // -50 dB is silence in a normal room, 0 dB is as loud as the file can hold.
    Some((1.0 + top / 50.0).clamp(0.0, 1.0) as f32)
}

