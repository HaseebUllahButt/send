//! Small helpers around GStreamer, shared by every part that moves pictures or sound.

use gst::prelude::*;
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::thread;
use std::time::Duration;

pub type Result<T> = std::result::Result<T, String>;

/// Start GStreamer. The first call reads its list of parts, later calls cost nothing.
pub fn init() -> Result<()> {
    static DONE: OnceLock<Result<()>> = OnceLock::new();
    DONE.get_or_init(|| gst::init().map_err(|e| format!("GStreamer did not start. {e}"))).clone()
}

/// Every pipeline uses this one clock. That is what keeps sound and picture together.
fn clock() -> &'static gst::Clock {
    static CLOCK: OnceLock<gst::Clock> = OnceLock::new();
    CLOCK.get_or_init(gst::SystemClock::obtain)
}

/// Clock time in seconds.
pub fn now() -> f64 {
    seconds(clock().time())
}

pub fn seconds(time: gst::ClockTime) -> f64 {
    time.nseconds() as f64 / 1e9
}

pub fn has(element: &str) -> bool {
    init().is_ok() && gst::ElementFactory::find(element).is_some()
}

/// Opens once. Others can wait for it.
#[derive(Default)]
pub struct Gate {
    open: Mutex<bool>,
    change: Condvar,
}

impl Gate {
    pub fn set(&self, open: bool) {
        *self.open.lock().unwrap() = open;
        self.change.notify_all();
    }

    /// True when it opened in time.
    pub fn wait(&self, limit: Duration) -> bool {
        let open = self.open.lock().unwrap();
        *self.change.wait_timeout_while(open, limit, |open| !*open).unwrap().0
    }
}

pub enum Said {
    /// The first error only.
    Error(String),
    End,
    Element(gst::Structure),
}

type Listener = Arc<dyn Fn(Said) + Send + Sync>;

/// A pipeline on the shared clock, with a plain callback for errors and the end.
pub struct Pipeline {
    pub gst: gst::Pipeline,
    listener: Arc<Mutex<Option<Listener>>>,
    error: Arc<Mutex<Option<String>>>,
}

impl Pipeline {
    pub fn new(description: &str, listener: impl Fn(Said) + Send + Sync + 'static) -> Result<Pipeline> {
        init()?;
        let made = gst::parse::launch(description).map_err(|e| e.to_string())?;
        let made = made.downcast::<gst::Pipeline>().map_err(|_| "not a pipeline")?;
        made.use_clock(Some(clock()));
        let listener: Arc<Mutex<Option<Listener>>> = Arc::new(Mutex::new(Some(Arc::new(listener))));
        let error = Arc::new(Mutex::new(None));
        let (to, first) = (listener.clone(), error.clone());
        // This runs at once in the thread that sent the message, so no main loop is needed.
        made.bus().ok_or("no bus")?.set_sync_handler(move |_, message| {
            let said = match message.view() {
                gst::MessageView::Error(e) => {
                    let text = e.error().message().to_owned();
                    let mut first = first.lock().unwrap();
                    if first.is_none() {
                        *first = Some(text.clone());
                        Some(Said::Error(text))
                    } else {
                        None
                    }
                }
                gst::MessageView::Eos(_) => Some(Said::End),
                gst::MessageView::Element(e) => e.structure().map(|s| Said::Element(s.to_owned())),
                _ => None,
            };
            let to = to.lock().unwrap().clone();
            if let (Some(said), Some(to)) = (said, to) {
                to(said);
            }
            gst::BusSyncReply::Drop
        });
        Ok(Pipeline { gst: made, listener, error })
    }

    pub fn get(&self, name: &str) -> gst::Element {
        self.gst.by_name(name).unwrap_or_else(|| panic!("the pipeline has no part called {name}"))
    }

    pub fn source(&self, name: &str) -> gst_app::AppSrc {
        self.get(name).downcast().expect("an appsrc")
    }

    pub fn sink(&self, name: &str) -> gst_app::AppSink {
        self.get(name).downcast().expect("an appsink")
    }

    /// Call this for each new buffer that arrives at the sink called "out".
    pub fn on_sample(&self, sample: impl Fn(&gst::Sample) + Send + Sync + 'static) {
        self.sink("out").set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    if let Ok(got) = sink.pull_sample() {
                        sample(&got);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap().clone()
    }

    pub fn play(&self) -> Result<()> {
        if self.gst.set_state(gst::State::Playing).is_err() {
            self.stop(Duration::from_secs(2));
            return Err(self.error().unwrap_or_else(|| "The recording parts did not start.".into()));
        }
        Ok(())
    }

    /// Close it. A broken screen or camera can refuse to close, so never wait for long.
    pub fn stop(&self, limit: Duration) {
        *self.listener.lock().unwrap() = None;
        let (tell, closed) = mpsc::channel();
        let pipeline = self.gst.clone();
        thread::spawn(move || {
            let _ = pipeline.set_state(gst::State::Null);
            drop(pipeline);
            let _ = tell.send(());
        });
        let _ = closed.recv_timeout(limit);
    }
}
