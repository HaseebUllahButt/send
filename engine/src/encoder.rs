//! Chooses a video encoder that works here.

use crate::pipe::{Gate, Pipeline, Result, Said, has};
use send_core::budget::AUDIO_KBPS;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub struct Encoder {
    pub name: &'static str,
    hardware: bool,
}

const ENCODERS: [Encoder; 6] = [
    Encoder { name: "vtenc_h264", hardware: true },
    Encoder { name: "nvh264enc", hardware: true },
    Encoder { name: "vah264enc", hardware: true },
    Encoder { name: "vah264lpenc", hardware: true },
    Encoder { name: "x264enc", hardware: false },
    Encoder { name: "openh264enc", hardware: false },
];

impl Encoder {
    pub fn text(&self, kbps: u32, gop: u32) -> String {
        match self.name {
            "nvh264enc" => format!("nvh264enc name=enc bitrate={kbps} gop-size={gop}"),
            "vtenc_h264" => format!(
                "vtenc_h264 name=enc bitrate={kbps} max-keyframe-interval={gop} realtime=true allow-frame-reordering=false"
            ),
            "x264enc" => format!(
                "x264enc name=enc bitrate={kbps} key-int-max={gop} speed-preset=veryfast vbv-buf-capacity=2000 bframes=0"
            ),
            "openh264enc" => format!(
                "openh264enc name=enc bitrate={} gop-size={gop} rate-control=bitrate complexity=low",
                kbps * 1000
            ),
            name => format!(
                "{name} name=enc rate-control=vbr target-percentage=85 bitrate={kbps} key-int-max={gop} target-usage=4"
            ),
        }
    }

    /// The number for the encoder's own "bitrate" setting.
    pub fn bitrate(&self, kbps: u32) -> u32 {
        if self.name == "openh264enc" { kbps * 1000 } else { kbps }
    }

    /// Encode a few empty frames. A listed hardware encoder is not always a working one.
    fn works(&self) -> bool {
        if !has(self.name) {
            return false;
        }
        let done = Arc::new((Gate::default(), Mutex::new(false)));
        let tell = done.clone();
        let test = Pipeline::new(
            &format!(
                "videotestsrc num-buffers=2 pattern=black ! video/x-raw,format=NV12,width=640,height=360,framerate=30/1 \
                 ! {} ! h264parse ! fakesink sync=false",
                self.text(2000, 30)
            ),
            move |said| {
                *tell.1.lock().unwrap() |= matches!(said, Said::End);
                if !matches!(said, Said::Element(_)) {
                    tell.0.set(true);
                }
            },
        );
        let Ok(test) = test else { return false };
        let good = test.play().is_ok() && done.0.wait(Duration::from_secs(4)) && *done.1.lock().unwrap();
        test.stop(Duration::from_secs(1));
        good
    }
}

/// The best encoder here. The answer is kept.
pub fn choose(hardware: bool) -> Result<&'static Encoder> {
    static ANY: OnceLock<Option<&'static Encoder>> = OnceLock::new();
    static SOFTWARE: OnceLock<Option<&'static Encoder>> = OnceLock::new();
    crate::pipe::init()?;
    let kept = if hardware { &ANY } else { &SOFTWARE };
    kept.get_or_init(|| ENCODERS.iter().find(|e| (hardware || !e.hardware) && e.works()))
        .ok_or_else(|| "No video encoder was found. Install the x264 part of GStreamer (see the README).".into())
}

pub fn audio() -> Result<String> {
    ["fdkaacenc", "avenc_aac", "voaacenc"]
        .into_iter()
        .find(|name| has(name))
        .map(|name| format!("{name} bitrate={}", AUDIO_KBPS * 1000))
        .ok_or_else(|| "No AAC sound encoder was found. Install the libav part of GStreamer (see the README).".into())
}
