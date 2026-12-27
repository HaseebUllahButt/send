//! Holds the state of a recording. Every call returns at once; the work is on the studio's own thread.

use crate::camera::Camera;
use crate::face::{Bubble, Newest};
use crate::pipe::{self, now};
use crate::recorder::{Inner as Piece, Plan, Recorder, Trouble};
use crate::render::render;
use crate::screen::{Capture, NoScreen};
use crate::sound::Sound;
use crate::{DrawnFace, Event, Saved, Settings, Target, encoder};
use send_core::Take;
use send_core::take::Data;
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

enum Order {
    Warm,
    Camera(Option<String>),
    Microphone(Option<String>, bool),
    Mute(bool),
    Arm(Box<(Settings, Target)>),
    Opened(u32, Result<Capture, NoScreen>),
    Go,
    Hold(Option<f64>),
    Rewind(f64),
    RewindTo(f64),
    Undo,
    Mark(f64),
    Retry,
    Finish,
    Discard,
    /// The piece with this number has a problem.
    Trouble(u32, Trouble),
    ScreenLost(u32),
    SoundLost(u32),
    Trim(PathBuf, f64, f64),
    SaveTake(PathBuf),
    Quit,
}

type Tell = Arc<dyn Fn(Event) + Send + Sync>;

/// What the interface can read at any time.
#[derive(Default)]
struct Live {
    before: f64,
    piece: Option<Arc<Piece>>,
    markers: Vec<f64>,
    can_undo: bool,
    size: Option<(u32, u32)>,
}

impl Live {
    fn seconds(&self) -> f64 {
        let now_in = |piece: &Arc<Piece>| {
            let line = piece.timeline.lock().unwrap();
            if line.parts.is_empty() { 0.0 } else { line.length(now()) }
        };
        self.before + self.piece.as_ref().map_or(0.0, now_in)
    }
}

pub struct Studio {
    orders: Sender<Order>,
    live: Arc<Mutex<Live>>,
    face: Arc<Mutex<Option<DrawnFace>>>,
    thread: Option<JoinHandle<()>>,
}

impl Studio {
    pub fn new(on_event: impl Fn(Event) + Send + Sync + 'static) -> Studio {
        let (orders, inbox) = mpsc::channel();
        let (live, face) = (Arc::default(), Arc::default());
        let mut desk = Desk {
            orders: orders.clone(),
            tell: Arc::new(on_event),
            live: Arc::clone(&live),
            face: Arc::clone(&face),
            picture: Arc::default(),
            piece: Arc::default(),
            state: State::Idle,
            job: None,
            capture: None,
            closing: None,
            take: None,
            recorder: None,
            camera: None,
            sound: None,
            muted: false,
            wants_go: false,
            rewound: false,
            opening: 0,
            pieces: 0,
            sounds: 0,
            savers: Vec::new(),
        };
        let thread = thread::Builder::new().name("studio".into()).spawn(move || desk.run(inbox)).ok();
        Studio { orders, live, face, thread }
    }

    fn order(&self, order: Order) {
        let _ = self.orders.send(order);
    }

    /// Get GStreamer and the encoder ready in the background.
    pub fn warm(&self) {
        self.order(Order::Warm);
    }

    /// An id from `cameras()`. None closes the camera.
    pub fn camera(&self, id: Option<String>) {
        self.order(Order::Camera(id));
    }

    /// An id from `microphones()`, or "default". None records no voice.
    pub fn microphone(&self, id: Option<String>, system_sound: bool) {
        self.order(Order::Microphone(id, system_sound));
    }

    pub fn mute(&self, on: bool) {
        self.order(Order::Mute(on));
    }

    /// Open the screen and make a take. `Armed` follows.
    pub fn arm(&self, settings: Settings, target: Target) {
        self.order(Order::Arm(Box::new((settings, target))));
    }

    /// Record from the held point. Before `Armed`, it records as soon as everything is ready.
    pub fn go(&self) {
        self.order(Order::Go);
    }

    pub fn hold(&self) {
        // The moment of the press counts, not the moment the studio gets to it.
        let at = self.live.lock().unwrap().piece.is_some().then(now);
        self.order(Order::Hold(at));
    }

    /// Cut this many seconds back, then hold. A second call before `go` goes back further.
    pub fn rewind(&self, seconds: f64) {
        self.order(Order::Rewind(seconds));
    }

    pub fn rewind_to(&self, at: f64) {
        self.order(Order::RewindTo(at));
    }

    /// Bring back what the last rewind took away, then hold.
    pub fn undo(&self) {
        self.order(Order::Undo);
    }

    pub fn mark(&self) {
        self.order(Order::Mark(self.seconds()));
    }

    /// Keep this take as an earlier take and hold at the start of a new one.
    pub fn retry(&self) {
        self.order(Order::Retry);
    }

    pub fn finish(&self) {
        self.order(Order::Finish);
    }

    pub fn discard(&self) {
        self.order(Order::Discard);
    }

    pub fn face(&self, face: Option<DrawnFace>) {
        *self.face.lock().unwrap() = face;
    }

    pub fn seconds(&self) -> f64 {
        self.live.lock().unwrap().seconds()
    }

    pub fn can_undo(&self) -> bool {
        self.live.lock().unwrap().can_undo
    }

    pub fn markers(&self) -> Vec<f64> {
        self.live.lock().unwrap().markers.clone()
    }

    /// The size of the video, once `Armed` came.
    pub fn size(&self) -> Option<(u32, u32)> {
        self.live.lock().unwrap().size
    }

    /// Save only `start` to `end`, as "<name> trimmed.mp4" beside the full video. `Saved` follows.
    pub fn trim(&self, take: PathBuf, start: f64, end: f64) {
        self.order(Order::Trim(take, start, end));
    }

    /// Make a video of an earlier take.
    pub fn save_take(&self, take: PathBuf) {
        self.order(Order::SaveTake(take));
    }
}

impl Drop for Studio {
    /// Ends the piece that is being recorded, so nothing is lost, and waits for videos that are being saved.
    fn drop(&mut self) {
        self.order(Order::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Idle,
    Opening,
    Held,
    Recording,
}

struct Desk {
    orders: Sender<Order>,
    tell: Tell,
    live: Arc<Mutex<Live>>,
    face: Arc<Mutex<Option<DrawnFace>>>,
    picture: Newest,
    /// Where sound goes now.
    piece: Arc<Mutex<Option<Arc<Piece>>>>,
    state: State,
    job: Option<Box<(Settings, Target)>>,
    capture: Option<Capture>,
    /// The last screen, while it closes.
    closing: Option<JoinHandle<()>>,
    take: Option<Take>,
    recorder: Option<Recorder>,
    camera: Option<Camera>,
    sound: Option<Sound>,
    muted: bool,
    wants_go: bool,
    rewound: bool, // and nothing recorded since
    opening: u32,
    pieces: u32,
    sounds: u32,
    savers: Vec<JoinHandle<()>>,
}

impl Desk {
    fn tell(&self, event: Event) {
        (self.tell)(event);
    }

    fn run(&mut self, inbox: Receiver<Order>) {
        while let Ok(order) = inbox.recv() {
            match order {
                Order::Quit => break,
                order => self.handle(order),
            }
        }
        self.close_piece(); // an unfinished take is saved at the next start, by `recover`
        self.drop_capture();
        if let Some(closing) = self.closing.take() {
            let _ = closing.join();
        }
        if let Some(camera) = self.camera.take() {
            camera.close();
            if let Some(thread) = camera.thread {
                let _ = thread.join();
            }
        }
        if let Some(sound) = self.sound.take() {
            sound.close();
        }
        for saver in self.savers.drain(..) {
            let _ = saver.join();
        }
    }

    fn handle(&mut self, order: Order) {
        let active = matches!(self.state, State::Held | State::Recording);
        match order {
            Order::Warm => {
                thread::spawn(|| {
                    let _ = encoder::choose(true);
                });
            }
            Order::Camera(id) => self.open_camera(id),
            Order::Microphone(id, system) => self.open_sound(id, system),
            Order::Mute(on) => {
                self.muted = on;
                if let Some(sound) = &self.sound {
                    sound.mute(on);
                }
            }
            Order::Arm(job) if self.state == State::Idle => self.arm(job),
            Order::Opened(number, result) => self.opened(number, result),
            Order::Go if self.state == State::Opening => self.wants_go = true,
            Order::Go if self.state == State::Held => self.go(),
            Order::Hold(_) if self.state == State::Opening => self.wants_go = false,
            Order::Hold(at) if self.state == State::Recording => {
                if let (Some(recorder), Some(at)) = (&self.recorder, at.or_else(|| Some(now()))) {
                    recorder.pause(at);
                }
                self.held();
            }
            Order::Rewind(back) if active => self.rewind(|seconds| (seconds - back).max(0.0)),
            Order::RewindTo(at) if active => self.rewind(|_| at.max(0.0)),
            Order::Undo if active && self.take.as_ref().is_some_and(Take::can_undo) => {
                self.close_piece();
                self.change_take(|take| take.undo());
                self.rewound = false;
                self.next_piece();
                self.held();
            }
            Order::Mark(at) if active => {
                self.change_take(|take| take.mark(at));
                self.show();
            }
            Order::Retry if active => self.retry(),
            Order::Finish | Order::Discard if self.state == State::Opening => {
                self.opening += 1; // what is still opening is closed when it arrives
                self.idle();
                self.tell(Event::Discarded);
            }
            Order::Finish if active => self.finish(None),
            Order::Discard if active => {
                if let Some(recorder) = self.take_recorder() {
                    recorder.abandon();
                }
                if let Some(take) = self.take.take() {
                    take.delete();
                }
                self.drop_capture();
                self.idle();
                self.tell(Event::Discarded);
            }
            Order::Trouble(number, trouble) if active && number == self.pieces => self.finish(Some(match trouble {
                Trouble::Full => "The file reached your size limit, so the recording ended there.".into(),
                Trouble::Broke(text) => format!("The recording stopped early. {text}"),
            })),
            Order::ScreenLost(number) if active && number == self.opening => self.finish(Some(
                "The screen stopped sending pictures, so the recording ended. Everything before that is saved.".into(),
            )),
            Order::SoundLost(number) if number == self.sounds => {
                if let Some(sound) = self.sound.take() {
                    sound.close();
                }
                self.sound_lost();
            }
            Order::Trim(folder, start, end) => self.trim(folder, start, end),
            Order::SaveTake(folder) => match Take::open(&folder) {
                Ok(take) => self.save(take, true),
                Err(_) => self.tell(Event::Failed("That take is not there any more.".into())),
            },
            _ => {}
        }
    }

    // Camera and microphone

    fn open_camera(&mut self, id: Option<String>) {
        *self.picture.lock().unwrap() = None;
        let before = self.camera.take();
        let Some(id) = id else {
            if let Some(before) = before {
                before.close();
                // Keep it, so that the next camera waits until this one has let go.
                self.camera = Some(before);
            }
            return;
        };
        let (tell, newest) = (self.tell.clone(), self.picture.clone());
        let (lost, gone) = (self.tell.clone(), self.picture.clone());
        let picture = move |frame: Arc<crate::Frame>| {
            *newest.lock().unwrap() = Some(frame.clone());
            tell(Event::Camera(frame));
        };
        self.camera = Some(Camera::open(id, before, picture, move |text| {
            *gone.lock().unwrap() = None;
            lost(Event::CameraLost(text));
        }));
    }

    fn sound_lost(&self) {
        let text = "The microphone stopped or could not start. Pick another one, or check that it is plugged in.";
        self.tell(Event::SoundLost(text.into()));
    }

    fn open_sound(&mut self, mic: Option<String>, system: bool) {
        if let Some(old) = self.sound.take() {
            old.close();
        }
        self.sounds += 1;
        if mic.is_none() && !system {
            return;
        }
        let (piece, tell) = (self.piece.clone(), self.tell.clone());
        let (orders, number) = (self.orders.clone(), self.sounds);
        let opened = Sound::open(
            mic.as_deref(),
            system,
            self.muted,
            move |at, data| {
                let piece = piece.lock().unwrap().clone();
                if let Some(piece) = piece {
                    piece.add_sound(at, data);
                }
            },
            move |level| tell(Event::Level(level)),
            move |_| {
                let _ = orders.send(Order::SoundLost(number));
            },
        );
        match opened {
            Ok(sound) => self.sound = Some(sound),
            Err(_) => self.sound_lost(),
        }
    }

    // Recording

    fn arm(&mut self, job: Box<(Settings, Target)>) {
        self.opening += 1;
        self.state = State::Opening;
        self.wants_go = false;
        let (number, orders) = (self.opening, self.orders.clone());
        let (settings, target) = *job.clone();
        self.job = Some(job);
        let closing = self.closing.take();
        thread::spawn(move || {
            let hardware = settings.hardware;
            // Both take time, so do them together.
            let encoder = thread::spawn(move || encoder::choose(hardware).map(drop));
            let restore = settings.restore.get(&settings.record).and_then(|v| v.as_str()).map(str::to_owned);
            let lost = orders.clone();
            // Some desktops cannot open a screen while the last one still closes.
            if let Some(closing) = closing {
                let _ = closing.join();
            }
            let opened = Capture::open(target, settings.tallest(), settings.fps.max(1), restore, move |_| {
                let _ = lost.send(Order::ScreenLost(number));
            });
            let result = match (opened, encoder.join().unwrap_or_else(|_| Err("The encoder stopped.".into()))) {
                (Ok(capture), Err(error)) => {
                    capture.close();
                    Err(NoScreen::Failed(error))
                }
                (opened, _) => opened,
            };
            if let Err(mpsc::SendError(Order::Opened(_, Ok(capture)))) = orders.send(Order::Opened(number, result)) {
                capture.close();
            }
        });
    }

    fn opened(&mut self, number: u32, result: Result<Capture, NoScreen>) {
        let wanted = number == self.opening && self.state == State::Opening;
        match result {
            Ok(capture) if wanted => {
                if let (Some(restore), Some(job)) = (capture.restore(), &self.job) {
                    self.tell(Event::Restore(job.0.record.clone(), restore));
                }
                self.live.lock().unwrap().size = Some(capture.size());
                self.capture = Some(capture);
                if self.new_take() && self.next_piece() {
                    self.state = State::Held;
                    self.show();
                    self.tell(Event::Armed);
                    if self.wants_go {
                        self.go();
                    }
                }
            }
            Ok(capture) => capture.close(),
            Err(_) if !wanted => {}
            Err(NoScreen::Cancelled) => {
                self.idle();
                self.tell(Event::Cancelled);
            }
            Err(NoScreen::Failed(text)) => {
                self.idle();
                self.tell(Event::Failed(text));
            }
        }
    }

    /// False when it did not work. The reason is told.
    fn new_take(&mut self) -> bool {
        let (Some(job), Some(capture)) = (&self.job, &self.capture) else { return false };
        let settings = &job.0;
        let data = Data {
            state: "recording".into(),
            created: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()),
            size: capture.size(),
            fps: settings.fps.max(1),
            quality: settings.quality.clone(),
            limit_mb: settings.limit_mb,
            planned: settings.planned_seconds(),
            pieces: Vec::new(),
            markers: Vec::new(),
            count: 0,
            saved: None,
            other: Default::default(),
        };
        let name = glib::DateTime::now_local().and_then(|t| t.format("%Y-%m-%d %H.%M.%S"));
        let name = name.map_or("recording".into(), |n| n.to_string());
        match Take::new(&settings.takes_folder(), &name, data) {
            Ok(take) => {
                self.take = Some(take);
                self.rewound = false;
                true
            }
            Err(error) => {
                let text = format!("The save folder cannot be used. {error}: {}", settings.save_folder().display());
                self.drop_capture();
                self.idle();
                self.tell(Event::Failed(text));
                false
            }
        }
    }

    /// Get the next piece ready, so that `go` starts at once.
    fn next_piece(&mut self) -> bool {
        let (Some(job), Some(capture), Some(take)) = (&self.job, &self.capture, &mut self.take) else { return false };
        let settings = &job.0;
        let before = (take.seconds(), take.bytes());
        self.pieces += 1;
        let (orders, number) = (self.orders.clone(), self.pieces);
        let bubble = matches!(job.1, Target::Window(_)).then(|| Bubble::new(self.picture.clone(), self.face.clone()));
        let made = encoder::choose(settings.hardware).and_then(|encoder| {
            let plan = Plan {
                path: take.next_piece().map_err(|e| e.to_string())?,
                size: take.data.size,
                fps: take.data.fps,
                quality: take.data.quality.clone(),
                limit_mb: take.data.limit_mb,
                planned: if take.data.planned > 0.0 { take.data.planned } else { 300.0 },
                delay: settings.voice_delay_ms / 1000.0,
                before,
                encoder,
            };
            Recorder::new(plan, capture.latest(), bubble, move |trouble| {
                let _ = orders.send(Order::Trouble(number, trouble));
            })
        });
        match made {
            Ok(recorder) => {
                *self.piece.lock().unwrap() = Some(recorder.inner.clone());
                self.recorder = Some(recorder);
                self.show();
                true
            }
            Err(error) => {
                let _ = take.end_piece(0);
                let text = format!("Recording could not start. {error}");
                if take.frames() > 0 {
                    self.tell(Event::Notice(text));
                    return true; // what is there stays, and `go` tries again
                }
                if let Some(take) = self.take.take() {
                    take.delete();
                }
                self.drop_capture();
                self.idle();
                self.tell(Event::Failed(text));
                false
            }
        }
    }

    fn go(&mut self) {
        if self.recorder.is_none() {
            self.next_piece();
        }
        if let Some(recorder) = &mut self.recorder {
            recorder.begin();
            self.rewound = false;
            self.state = State::Recording;
            self.tell(Event::Recording);
        }
    }

    fn held(&mut self) {
        if self.take.is_some() {
            self.state = State::Held;
            self.show();
            self.tell(Event::Held);
        }
    }

    fn take_recorder(&mut self) -> Option<Recorder> {
        *self.piece.lock().unwrap() = None;
        let mut live = self.live.lock().unwrap();
        live.before = live.seconds();
        live.piece = None;
        self.recorder.take()
    }

    /// Finish the piece. Gives the error when it broke on the way.
    fn close_piece(&mut self) -> Option<String> {
        let recorder = self.take_recorder()?;
        let (frames, trouble) = if recorder.begun() {
            recorder.pause(now());
            // The sound of the last moments still comes in.
            *self.piece.lock().unwrap() = Some(recorder.inner.clone());
            let ended = recorder.stop();
            *self.piece.lock().unwrap() = None;
            ended
        } else {
            recorder.abandon();
            (0, None)
        };
        self.change_take(|take| take.end_piece(frames));
        trouble
    }

    fn change_take(&mut self, change: impl FnOnce(&mut Take) -> std::io::Result<()>) {
        if let Some(take) = &mut self.take
            && let Err(error) = change(take)
        {
            self.tell(Event::Notice(format!("The save folder cannot be used. {error}")));
        }
    }

    fn rewind(&mut self, to: impl Fn(f64) -> f64) {
        {
            // Show the new time at once. The work below takes a moment.
            let mut live = self.live.lock().unwrap();
            live.before = to(live.seconds());
            live.piece = None;
        }
        self.close_piece();
        let more = self.rewound;
        self.change_take(|take| take.rewind(to(take.seconds()), more));
        if self.next_piece() {
            self.rewound = true;
            self.held();
        }
    }

    fn retry(&mut self) {
        {
            let mut live = self.live.lock().unwrap();
            live.before = 0.0;
            live.piece = None;
        }
        self.close_piece();
        if let Some(mut take) = self.take.take() {
            if take.frames() > 0 {
                take.data.state = "parked".into();
                let _ = take.save();
            } else {
                take.delete();
            }
        }
        if self.new_take() && self.next_piece() {
            self.held();
        }
    }

    // The end

    fn finish(&mut self, message: Option<String>) {
        let message = self.close_piece().map(|t| format!("The recording stopped early. {t}")).or(message);
        self.drop_capture();
        let take = self.take.take();
        self.idle();
        match take {
            Some(take) if take.frames() > 0 => {
                if let Some(message) = message {
                    self.tell(Event::Notice(message));
                }
                self.save(take, false);
            }
            Some(take) => {
                take.delete();
                self.tell(Event::Failed(message.unwrap_or("Nothing was recorded.".into())));
            }
            None => {}
        }
    }

    fn save(&mut self, mut take: Take, parked: bool) {
        self.tell(Event::Saving);
        let settings = self.job.as_ref().map_or_else(Settings::load, |job| job.0.clone());
        let name = take.folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // An earlier take goes beside the folder it was kept in, even when the save folder changed since.
        let kept = take.folder.parent().and_then(|p| p.parent()).filter(|_| parked).map(PathBuf::from);
        let path = kept.unwrap_or_else(|| settings.save_folder()).join(format!("Demo {name}.mp4"));
        let tell = self.tell.clone();
        self.savers.retain(|s| !s.is_finished());
        self.savers.push(thread::spawn(move || match render(&take, &path, 0.0, None, settings.hardware) {
            Ok(()) => {
                take.data.state = "saved".into();
                take.data.saved = Some(path.clone());
                let _ = take.save();
                let bytes = fs::metadata(&path).map_or(0, |m| m.len());
                tell(Event::Saved(Saved { path, seconds: take.seconds(), bytes, take: take.folder }));
            }
            Err(error) => {
                take.data.state = "parked".into();
                let _ = take.save();
                tell(Event::Failed(format!("The file could not be made, but the take is kept. {error}")));
            }
        }));
    }

    fn trim(&mut self, folder: PathBuf, start: f64, end: f64) {
        self.tell(Event::Saving);
        let hardware = self.job.as_ref().is_none_or(|job| job.0.hardware);
        let tell = self.tell.clone();
        self.savers.retain(|s| !s.is_finished());
        self.savers.push(thread::spawn(move || {
            let work = || -> pipe::Result<Saved> {
                let take = Take::open(&folder).map_err(|e| e.to_string())?;
                let full = take.data.saved.clone().ok_or("The full video is not there.")?;
                let name = full.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let path = full.with_file_name(format!("{name} trimmed.mp4"));
                let end = end.min(take.seconds());
                render(&take, &path, start.max(0.0), Some(end), hardware)?;
                let bytes = fs::metadata(&path).map_or(0, |m| m.len());
                Ok(Saved { path, seconds: end - start.max(0.0), bytes, take: folder.clone() })
            };
            tell(match work() {
                Ok(saved) => Event::Saved(saved),
                Err(error) => {
                    Event::Failed(format!("The trim did not work. Your full recording is safe. {error}"))
                }
            });
        }));
    }

    // Shared

    fn drop_capture(&mut self) {
        if let Some(capture) = self.capture.take() {
            self.closing = Some(thread::spawn(move || capture.close()));
        }
    }

    fn idle(&mut self) {
        self.state = State::Idle;
        self.wants_go = false;
        self.rewound = false;
        *self.live.lock().unwrap() = Live::default();
    }

    /// Copy what the interface reads.
    fn show(&self) {
        let mut live = self.live.lock().unwrap();
        if let Some(take) = &self.take {
            live.before = take.seconds();
            live.markers = take.data.markers.clone();
            live.can_undo = take.can_undo();
        }
        live.piece = self.recorder.as_ref().map(|r| r.inner.clone());
    }
}
