//! The camera: small square pictures for the face. Runs on its own thread.

use crate::Frame;
use crate::pipe::Pipeline;
use crate::pipe::Said;
use crate::render::frame_of;
use std::env;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Pixels on each side of the picture.
pub const SIDE: u32 = 480;

enum News {
    First,
    Error,
    Stop,
}

pub struct Camera {
    tell: Sender<News>,
    pub thread: Option<JoinHandle<()>>,
}

impl Camera {
    /// `before` is the camera that was open. It lets go first, so the same one can open again.
    pub fn open(
        device: String,
        before: Option<Camera>,
        frame: impl Fn(Arc<Frame>) + Send + Sync + 'static,
        lost: impl Fn(String) + Send + 'static,
    ) -> Camera {
        let (tell, news) = mpsc::channel();
        let (own, frame) = (tell.clone(), Arc::new(frame));
        let thread = thread::spawn(move || {
            if let Some(mut before) = before {
                let _ = before.tell.send(News::Stop);
                before.thread.take().map(JoinHandle::join);
            }
            // "auto" is the first camera. A computer without one simply shows no face.
            let device = if device == "auto" { crate::cameras().first().map(|c| c.id.clone()) } else { Some(device) };
            let Some(device) = device else { return };
            for route in routes(&device) {
                let made = Pipeline::new(
                    &format!(
                        "{route} ! queue leaky=downstream max-size-buffers=1 ! aspectratiocrop aspect-ratio=1/1 ! \
                         videoconvertscale ! video/x-raw,format=BGRA,width={SIDE},height={SIDE},pixel-aspect-ratio=1/1 ! \
                         appsink name=out sync=false max-buffers=1 drop=true enable-last-sample=false"
                    ),
                    {
                        let tell = own.clone();
                        move |said| {
                            if !matches!(said, Said::Element(_)) {
                                let _ = tell.send(News::Error);
                            }
                        }
                    },
                );
                let Ok(line) = made else { continue };
                let (tell, frame, first) = (own.clone(), frame.clone(), std::sync::Once::new());
                line.on_sample(move |sample| {
                    if let Some(picture) = frame_of(sample) {
                        first.call_once(|| {
                            let _ = tell.send(News::First);
                        });
                        frame(Arc::new(picture));
                    }
                });
                if line.play().is_err() {
                    while news.try_recv().is_ok() {}
                    continue;
                }
                let start = news.recv_timeout(Duration::from_secs(4));
                let running = matches!(start, Ok(News::First));
                let end = if running { news.recv().ok() } else { start.ok() };
                line.stop(Duration::from_secs(2));
                if matches!(end, Some(News::Stop)) || (running && end.is_none()) {
                    return;
                }
                if running {
                    lost("The camera stopped. Your recording goes on without your face.".into());
                    return;
                }
            }
            lost("The camera gives no picture. Another app may be using it.".into());
        });
        Camera { tell, thread: Some(thread) }
    }

    pub fn close(&self) {
        let _ = self.tell.send(News::Stop);
    }
}

fn routes(device: &str) -> Vec<String> {
    if fake() {
        let source = env::var("SEND_FAKE_CAMERA").unwrap_or_else(|_| "videotestsrc is-live=true pattern=smpte".into());
        return vec![format!("{source} ! video/x-raw,width=1280,height=720,framerate=30/1")];
    }
    let device = device.replace(['"', ' '], "");
    if cfg!(target_os = "macos") {
        return vec![format!("avfvideosrc device-index={device}")];
    }
    ["image/jpeg,width=1280,height=720,framerate=30/1 ! jpegdec", "image/jpeg ! jpegdec", "video/x-raw"]
        .iter()
        .map(|route| format!("v4l2src device={device} ! {route}"))
        .collect()
}

pub fn fake() -> bool {
    env::var("SEND_FAKE").is_ok_and(|v| v.contains("camera"))
}
