//! Holds the state and connects the parts. The bar comes first. All slow work starts after it.

use crate::bar::{self, Bar, Count, Hands, Notes, Tip};
use crate::card::{self, Card};
use crate::face::{self, Stage};
use crate::options::{self, Page, Side, Writing};
use crate::panel::{self, Idle, Panel, Place, Shelf, overlay};
use crate::say::{Out, Say, Then};
use crate::theme::{self, SHADE};
use crate::{area, keys};
use rune::popup::PopupHost;
use rune::{
    App as Rune, AppSpec, Cx, Display, DisplayTarget, El, FileDialogOptions, KeyPolicy, Live, NativeSurface, OverlayHandle, OverlayInput,
    OverlayPlacement, Phase, TextEdit, Tx, el,
};
use send_core::Settings;
use send_core::settings::Face;
use send_engine::{Device, Event, Studio, Target};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use std::{env, thread};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Ready,
    /// The screen opens, or a countdown runs.
    Starting,
    Recording,
    Paused,
    Saving,
}

/// Things that happen a little later.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Due {
    /// Everything that is slower than the bar.
    After,
    /// The next number, or the end of the count.
    Step,
    /// The full ring was seen, so it can run out.
    Ring,
    /// The number is off the screen now, so record.
    Go,
    /// Nobody uses the bar.
    Rest,
    Tip,
    Hands,
    Glide,
    /// Some desktops say nothing when a quick drag leaves the bar behind.
    Lost,
    Time,
    Save,
}

const EDGE: f32 = 10.0;
const GLIDE: f32 = 0.2;

pub type Act = Box<dyn FnOnce(&mut App, &mut Tx) + Send>;
type Post = Arc<dyn Fn(Act) + Send + Sync>;

#[derive(Clone)]
struct Screen {
    name: String,
    size: (f32, f32),
    scale: f64,
    display: DisplayTarget,
}

pub struct App {
    settings: Settings,
    state: State,
    shelf: Shelf,
    post: Post,
    out: Out,
    me: Arc<OnceLock<OverlayHandle<App>>>,
    screens: Vec<Screen>,
    due: Vec<(Due, Instant)>,

    bar: Panel<Bar>,
    tip: Panel<Tip>,
    side: Panel<Side>,
    count: Panel<Count>,
    notes: Panel<Notes>,
    hands: Panel<Hands>,
    stage: OverlayHandle<Stage>,
    frames: NativeSurface,
    card: Option<OverlayHandle<Card>>,
    writing: Option<OverlayHandle<Writing>>,
    area: Option<OverlayHandle<area::Area>>,

    open: bool,
    inside: bool,
    rested: bool,
    tip_for: usize,
    page: Page,
    words: String,        // the timer
    waited: f32,          // seconds until the desktop gave its screen
    at: (f32, f32),       // the top left of the pill, without the timer
    held: Option<((f32, f32), bool)>, // where it was at the press, and whether it moves
    dropped: Option<Instant>,
    glide: Option<((f32, f32), (f32, f32), Instant)>,

    studio: Option<Studio>,
    cameras: Vec<Device>,
    microphones: Vec<Device>,
    windows: Vec<Device>,
    window: Option<Device>, // the window to record, when there is one
    camera_on: Arc<AtomicBool>,
    /// A picture came since the camera was opened.
    camera_seen: Arc<AtomicBool>,
    seen: bool, // there is a picture of the camera
    armed: bool,
    counted: bool,
    left: (u32, f64),
    keys: Vec<(&'static str, String)>,
    private: bool,
    warm: bool,
    waiting: Vec<UnixStream>, // commands that want an answer when it records or is saved
}

fn answer(mut line: UnixStream, good: bool, words: &str) {
    let _ = line.write_all(format!("{}{words}", if good { '+' } else { '-' }).as_bytes());
}

/// Does this desktop show its own window to choose a screen?
fn asks() -> bool {
    !keys::on_niri() && env::var_os("WAYLAND_DISPLAY").is_some() && !env::var("SEND_FAKE").is_ok_and(|f| f.contains("screen"))
}

fn screens(found: &[Display]) -> Vec<Screen> {
    let mut all: Vec<_> = found.iter().map(|d| Screen {
        name: d.name.clone().unwrap_or_default(),
        size: (d.size.0 as f32 / d.scale as f32, d.size.1 as f32 / d.scale as f32),
        scale: d.scale,
        display: d.id.clone().map_or(DisplayTarget::Primary, DisplayTarget::Id),
    }).collect();
    if all.is_empty() {
        all.push(Screen { name: String::new(), size: (1280.0, 720.0), scale: 1.0, display: DisplayTarget::Primary });
    }
    all
}

/// The peg shows nothing. It only sees when the desktop changes between dark and light.
fn peg(app: &App, cx: &mut Cx<App>) -> El {
    if theme::seen(cx.system_dark(), cx.system_reduced_motion()) {
        (app.out)(Say::Look);
    }
    el().w_full().h_full()
}

fn listen(listener: UnixListener, peg: OverlayHandle<App>) {
    for line in listener.incoming().flatten() {
        let mut words = String::new();
        let _ = line.set_read_timeout(Some(Duration::from_secs(1)));
        if BufReader::new(&line).read_line(&mut words).is_ok() {
            let words: Vec<String> = words.trim_end().split('\x1f').map(Into::into).collect();
            peg.update_urgent(move |app, tx| {
                app.call(&words, line);
                app.settle(tx);
            });
        }
    }
}

/// When no window comes, say why, and do not let a command wait for ever.
fn watch(listener: UnixListener, ready: Arc<OnceLock<()>>) {
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(12));
        if ready.get().is_some() {
            return;
        }
        let why = "Send could not open its window. It needs a Vulkan driver for your graphics card. Run install.sh again to add it.";
        let _ = std::process::Command::new("notify-send").args(["Send", why]).status();
        let _ = std::fs::remove_file(crate::line::socket());
        let _ = listener.set_nonblocking(true);
        for line in listener.incoming().map_while(Result::ok) {
            answer(line, false, why);
        }
        std::process::exit(1);
    });
}

static POST: OnceLock<Post> = OnceLock::new();

/// What a shortcut key does, where the app takes the keys itself.
fn pressed<const N: usize>(_: &mut Idle, _: &mut Tx) {
    if let Some(post) = POST.get() {
        post(Box::new(|app, _| match keys::KEYS[N].0 {
            "go" => app.go_key(),
            "mute" => app.mute(),
            _ if matches!(app.state, State::Ready | State::Saving) => {}
            "toggle" => app.toggle(),
            what => app.act(what),
        }));
    }
}

pub fn run(listener: UnixListener, words: Vec<String>) {
    let ready: Arc<OnceLock<()>> = Arc::default();
    if let Ok(copy) = listener.try_clone() {
        watch(copy, ready.clone());
    }
    let mut settings = Settings::load();
    settings.muted = false; // never start with a silent microphone because of the last time
    let mut rune = Rune::new(AppSpec::new("Send", (10.0, 10.0), || Idle, |_: &Idle, _: &mut Cx<Idle>| el())).windowless();
    if let Some(held) = keys::direct() {
        let all: [fn(&mut Idle, &mut Tx); 6] = [pressed::<0>, pressed::<1>, pressed::<2>, pressed::<3>, pressed::<4>, pressed::<5>];
        for (key, act) in keys::KEYS.iter().zip(all) {
            rune = rune.global_shortcut_named(&format!("{held}+{}", key.1), key.0, key.2, act);
        }
    }
    // A Mac does not start an open app again. It only tells it.
    rune = rune.on_reopen(|_, _, _| {
        if let Some(post) = POST.get() {
            post(Box::new(|app, _| app.show()));
        }
        true
    });
    let me: Arc<OnceLock<OverlayHandle<App>>> = Arc::default();
    let line = me.clone();
    let post: Post = Arc::new(move |act| if let Some(peg) = line.get() {
        peg.update_urgent(move |app, tx| {
            act(app, tx);
            app.settle(tx);
        });
    });
    let _ = POST.set(post.clone());
    let send = post.clone();
    let out: Out = Arc::new(move |say| send(Box::new(move |app, tx| app.hear(say, tx))));

    let frames = NativeSurface::new();
    let clear = overlay("send-face", None, KeyPolicy::None, OverlayInput::Regions, DisplayTarget::Primary, face::view);
    let stage = rune.overlay(clear, Stage::new(frames.clone(), &settings, (1280.0, 720.0), out.clone()));
    let wake = stage.clone();
    frames.set_waker(Arc::new(move || wake.update_urgent(|_, tx| tx.live_only())));

    let app = App {
        settings, state: State::Ready, post, out, me: me.clone(), screens: Vec::new(), due: Vec::new(),
        shelf: Shelf { host: PopupHost::new(), app: rune.handle(), display: DisplayTarget::Primary, layers: panel::layers(), fixed: panel::fixed() },
        bar: Panel::new("send-bar", bar::view, false), tip: Panel::new("send-tip", bar::tip_view, true),
        side: Panel::new("send-side", options::view, false), count: Panel::new("send-count", bar::count_view, true),
        notes: Panel::new("send-words", bar::notes_view, true), hands: Panel::new("send-hands", bar::hands_view, false),
        stage, frames, card: None, writing: None, area: None, open: false, inside: false, rested: false, tip_for: 0, page: Page::Main,
        words: "0:00".into(), waited: 0.0, at: (0.0, 0.0), held: None, dropped: None, glide: None, studio: None, cameras: Vec::new(),
        microphones: Vec::new(), windows: Vec::new(), window: None, camera_on: Arc::default(), camera_seen: Arc::default(), seen: false, armed: false,
        counted: false, left: (0, 1.0), keys: Vec::new(), private: false, warm: false, waiting: Vec::new(),
    };
    let mut spec = overlay("send-private", Some((-1.0, 0.0, 1.0, 1.0)), KeyPolicy::None, OverlayInput::None, DisplayTarget::Primary, peg);
    spec.poll = Some(|app, _, tx| {
        app.settle(tx);
        false
    });
    spec.on_displays = Some(|app, _, found, tx| {
        app.screens = screens(found);
        app.settle(tx);
    });
    let peg = rune.overlay(spec, app);
    let _ = me.set(peg.clone());
    peg.show();
    let start = words[0] == "start";
    let again = peg.clone();
    peg.after_committed(move |app: &mut App, _, tx| {
        app.shelf.host.bind_overlay(&again);
        app.shelf.host.set_srgb_blend(true);
        app.shelf.host.set_system_dark(theme::dark());
        let post = app.post.clone();
        app.shelf.host.set_waker(move || post(Box::new(|_, _| {})));
        if app.screens.is_empty() {
            app.screens = screens(&rune::displays());
        }
        app.show();
        if start {
            app.record();
        }
        app.settle(tx);
        let _ = ready.set(());
        // Not sooner: without the peg no window can open.
        thread::spawn(move || listen(listener, again));
    });
    rune.run();
}

impl App {
    fn screen_number(&self) -> usize {
        self.screens.iter().position(|s| s.name == self.settings.monitor).unwrap_or(0)
    }

    fn screen(&self) -> Screen {
        let named = self.screens.iter().find(|s| s.name == self.settings.monitor);
        named.or(self.screens.first()).cloned().unwrap_or_else(|| screens(&[]).remove(0))
    }

    // Time -----------------------------------------------------------------

    fn later(&mut self, what: Due, seconds: f64) {
        self.cancel(what);
        self.due.push((what, Instant::now() + Duration::from_secs_f64(seconds)));
    }

    fn cancel(&mut self, what: Due) {
        self.due.retain(|d| d.0 != what);
    }

    /// After every step: do what is due, tell the pop-ups, and ask to be woken for the next thing.
    fn settle(&mut self, tx: &mut Tx) {
        for note in self.shelf.host.poll_events() {
            let shelf = &mut self.shelf;
            if self.bar.noted(shelf, &note) {
                self.later(Due::After, 0.0);
                continue;
            }
            self.side.noted(shelf, &note);
            self.tip.noted(shelf, &note);
            self.count.noted(shelf, &note);
            self.hands.noted(shelf, &note);
            self.notes.noted(shelf, &note);
        }
        while let Some(at) = self.due.iter().position(|d| d.1 <= Instant::now()) {
            let (what, _) = self.due.swap_remove(at);
            self.come(what);
        }
        self.shelf.host.schedule_retry_wake(tx);
        if let Some(next) = self.due.iter().map(|d| d.1).min() {
            tx.wake_after(next.saturating_duration_since(Instant::now()));
        }
    }

    fn come(&mut self, what: Due) {
        match what {
            Due::After => self.after_bar(),
            Due::Step => self.step(),
            Due::Ring => self.count.update(&mut self.shelf, |count| {
                count.left.set([0.0, 0.0]);
            }),
            Due::Go => if matches!(self.state, State::Starting | State::Recording) {
                self.draw_face();
                self.studio().go();
            },
            Due::Rest => {
                self.rested = true;
                self.show_bar();
            }
            Due::Tip => self.open_tip(),
            Due::Hands => self.hands.close(&mut self.shelf),
            Due::Glide => self.glide(),
            Due::Lost => self.drop_bar(),
            Due::Time => self.show_time(),
            Due::Save => self.save(),
        }
    }

    // Commands -------------------------------------------------------------

    fn call(&mut self, words: &[String], line: UnixStream) {
        let first = words.first().map_or("open", String::as_str);
        let second = words.get(1).map(String::as_str);
        let state = self.state;
        let going = !matches!(state, State::Ready | State::Saving);
        let said = match first {
            "open" => {
                self.show();
                ""
            }
            "go" => {
                self.go_key();
                ""
            }
            "start" | "wait" | "stop" => {
                match (first, going) {
                    ("start", false) => self.record(),
                    ("stop", true) => self.stop(),
                    ("stop", false) if state != State::Saving => return answer(line, false, "Nothing is recording."),
                    _ => {}
                }
                if first != "stop" && matches!(self.state, State::Recording | State::Paused) {
                    return answer(line, true, "Recording.");
                }
                return self.waiting.push(line);
            }
            "status" => return answer(line, true, &self.status()),
            "quit" => {
                if state != State::Ready {
                    return answer(line, false, "Send is recording. Stop first.");
                }
                self.save();
                self.shelf.app.quit();
                ""
            }
            "mute" => {
                self.mute();
                if self.settings.muted { "The microphone is muted." } else { "The microphone is on." }
            }
            "face" => {
                let mut face = self.settings.face.clone();
                match second.unwrap_or("hide") {
                    "hide" | "show" => face.visible = !face.visible,
                    "mirror" => face.mirror = !face.mirror,
                    shape @ ("circle" | "rounded" | "square") => face.shape = shape.into(),
                    corner @ ("top-left" | "top-right" | "bottom-left" | "bottom-right") => face.corner = Some(corner.into()),
                    _ => return answer(line, false, "Try: send face top-left"),
                }
                self.change_face(face);
                self.follow();
                ""
            }
            _ if !going => return answer(line, false, "Nothing is recording."),
            "pause" | "resume" | "toggle" => {
                if (first == "pause" && state == State::Recording) || (first == "resume" && state == State::Paused) || first == "toggle" {
                    self.toggle();
                }
                if self.state == State::Paused { "Paused." } else { "Recording." }
            }
            "rewind" => {
                match second {
                    Some("mark") => match self.studio().markers().last().copied() {
                        Some(at) => self.back_to(|studio| studio.rewind_to(at)),
                        None => return answer(line, false, "There is no mark yet."),
                    },
                    Some(text) => match text.parse::<f64>() {
                        Ok(seconds) => self.back_to(|studio| studio.rewind(seconds)),
                        Err(_) => return answer(line, false, "Say how many seconds, such as: send rewind 10"),
                    },
                    None => self.act("rewind"),
                }
                ""
            }
            "undo" | "retry" | "mark" | "discard" => {
                self.act(first);
                match first { "mark" => "Marked.", "discard" => "This take is deleted.", _ => "" }
            }
            _ => return answer(line, false, "Send does not know that. Try: send help"),
        };
        answer(line, true, said);
    }

    fn status(&self) -> String {
        let time = self.studio.as_ref().map_or(0.0, Studio::seconds);
        match self.state {
            State::Ready => "Nothing is recording.".into(),
            state => format!("{} {}", format!("{state:?}").to_lowercase(), send_core::clock(time)),
        }
    }

    fn reply(&mut self, good: bool, words: &str) {
        for line in self.waiting.drain(..) {
            answer(line, good, words);
        }
    }

    /// One key for everything: open, record, stop.
    fn go_key(&mut self) {
        match self.state {
            State::Ready if self.open => self.record(),
            State::Ready => self.show(),
            State::Starting | State::Recording | State::Paused => self.stop(),
            State::Saving => {}
        }
    }

    /// What the buttons and the commands share.
    fn act(&mut self, what: &str) {
        match what {
            "go" => self.go_key(),
            "toggle" => self.toggle(),
            "rewind" => {
                let seconds = self.settings.rewind_seconds;
                self.back_to(|studio| studio.rewind(seconds));
            }
            "retry" => self.back_to(Studio::retry),
            "undo" => self.back_to(Studio::undo),
            "mark" => self.studio().mark(),
            "mute" => self.mute(),
            "discard" => self.discard(),
            _ => {}
        }
    }

    fn hear(&mut self, say: Say, tx: &mut Tx) {
        // The end of a drag is not a press.
        let pressed = matches!(say, Say::Do(_) | Say::Record | Say::Gear | Say::Close);
        if pressed && (self.held.is_some_and(|h| h.1) || self.dropped.is_some_and(|at| at.elapsed().as_millis() < 120)) {
            return;
        }
        match say {
            Say::Do(what) => {
                self.close_side();
                self.act(what);
            }
            Say::Record => {
                self.close_side();
                if self.state == State::Ready { self.record() } else { self.stop() }
            }
            Say::Close => self.close(),
            Say::Gear => {
                self.close_tip();
                if self.side.is_open() && !matches!(self.page, Page::Words(_)) {
                    self.close_side();
                } else {
                    self.open_page(if self.state == State::Ready { Page::Main } else { Page::Now });
                }
            }
            Say::CloseSide => self.close_side(),
            Say::Tip(over) => {
                self.close_tip();
                if let Some(index) = over.filter(|_| self.held.is_none() && !self.side.is_open()) {
                    self.tip_for = index;
                    self.later(Due::Tip, 0.45);
                }
            }
            Say::Inside(inside) => {
                self.inside = inside;
                if inside { self.cancel(Due::Lost) } else if self.held.is_some() { self.later(Due::Lost, 0.3) }
                if inside { self.wake() } else { self.rest() }
            }
            Say::Drag(phase, dx, dy) => self.dragged(phase, dx, dy),
            Say::Page(page) => {
                match page {
                    Page::Record => self.windows = send_engine::windows(),
                    Page::Camera | Page::Microphone => self.look_for_devices(),
                    _ => {}
                }
                self.open_page(page);
            }
            Say::Set(change, then, page) => {
                let was = (self.settings.camera.clone(), self.settings.monitor.clone());
                change(&mut self.settings);
                if was.0 != self.settings.camera {
                    self.settings.face.visible = true;
                }
                self.changed();
                match then {
                    Then::Nothing => {}
                    Then::Devices => self.open_devices(),
                    Then::Place if was.1 != self.settings.monitor => return self.move_house(),
                    Then::Place => self.follow(),
                }
                if self.side.is_open() {
                    self.open_page(page);
                }
            }
            Say::Window(window) => {
                self.window = Some(window);
                self.settings.record = "window".into();
                self.changed();
                self.follow();
                self.open_page(Page::More);
            }
            Say::AreaFirst => self.choose_area(),
            Say::Area(chosen) => {
                if let Some(area) = self.area.take() {
                    area.close();
                }
                if let Some(chosen) = chosen {
                    (self.settings.area, self.settings.record) = (Some(chosen), "area".into());
                    self.changed();
                }
                self.show();
            }
            Say::Folder => {
                let options = FileDialogOptions { title: "Where to put your videos".into(), directory: Some(self.settings.save_folder()), ..Default::default() };
                tx.open_folder(options, |app: &mut App, chosen, tx| {
                    match chosen {
                        Ok(Some(folder)) => {
                            app.settings.folder = folder.to_string_lossy().into_owned();
                            app.changed();
                            app.open_page(Page::Main);
                        }
                        Ok(None) => {}
                        Err(why) => {
                            eprintln!("The folder window did not open. {why}");
                            app.tell("The folder window did not open. Install the package xdg-desktop-portal-gtk, then try again.");
                        }
                    }
                    app.settle(tx);
                });
            }
            Say::Take(take) => {
                self.close_side();
                self.turn(State::Saving);
                self.studio().save_take(take);
            }
            Say::NiriKeys => {
                let post = self.post.clone();
                thread::spawn(move || {
                    let done = keys::add();
                    post(Box::new(move |app, _| {
                        app.read_keys();
                        match done { Ok(_) => app.open_page(Page::Keys), Err(why) => app.tell(&why) }
                    }));
                });
            }
            Say::EditNotes => self.write_notes(),
            Say::Notes(words) => {
                self.settings.notes = words;
                self.changed();
                if let Some(writing) = self.writing.take() {
                    writing.close();
                }
            }
            Say::ShowNotes => {
                self.close_side();
                self.show_notes();
            }
            Say::ToMark => {
                self.close_side();
                if let Some(at) = self.studio().markers().last().copied() {
                    self.back_to(|studio| studio.rewind_to(at));
                }
            }
            Say::Face(face) => {
                self.cancel(Due::Hands);
                self.hands.close(&mut self.shelf);
                self.change_face(*face);
            }
            Say::FaceButton(face) => {
                self.change_face(*face);
                self.follow();
            }
            Say::FaceHover(over) => if over { self.open_hands() } else { self.later(Due::Hands, 0.35) },
            Say::CardClosed { again } => {
                self.close_card();
                if again {
                    self.show();
                }
            }
            Say::CardSize(trim) => if let Some(card) = &self.card {
                card.set_placement(Some(self.middle(card::size(trim))));
            },
            Say::Trim(take, from, to) => self.studio().trim(take, from, to),
            Say::Look => self.shelf.host.set_system_dark(theme::dark()),
        }
    }

    // Opening and closing --------------------------------------------------

    /// The bar, then everything else.
    fn show(&mut self) {
        self.close_card();
        if self.open {
            return;
        }
        self.open = true;
        let screen = self.screen();
        self.shelf.display = screen.display.clone();
        let y = self.settings.bar.height as f32 * screen.size.1 - bar::TALL / 2.0;
        self.at = self.nearest(self.settings.bar.side == "left", y);
        let bar = self.bar_now();
        let place = self.bar_place();
        self.bar.open(&mut self.shelf, place, move || bar);
        self.open = self.bar.is_open(); // else the next command tries again
        if !self.shelf.layers {
            self.later(Due::After, 0.0);
        }
    }

    fn after_bar(&mut self) {
        let first = !std::mem::replace(&mut self.warm, true);
        if first && let Ok(start) = env::var("SEND_TIMES") {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
            println!("bar shown after {} ms", now as i64 - start.parse::<i64>().unwrap_or(0));
        }
        self.studio().warm();
        if !self.open {
            return;
        }
        self.read_keys();
        self.follow();
        self.open_devices();
        self.look_for_devices();
        if first {
            let (settings, post) = (self.settings.clone(), self.post.clone());
            thread::spawn(move || if !send_engine::recover(&settings).is_empty() {
                post(Box::new(|app, _| app.tell("Send stopped during your last recording. The video is saved in your folder.")));
            });
        }
    }

    fn read_keys(&mut self) {
        self.keys = keys::KEYS.iter().filter_map(|k| Some((k.0, keys::shortcut(k.0)?))).collect();
        self.private = keys::installed() || cfg!(target_os = "macos");
    }

    fn look_for_devices(&self) {
        let post = self.post.clone();
        thread::spawn(move || {
            let found = (send_engine::cameras(), send_engine::microphones());
            post(Box::new(move |app, _| if (&app.cameras, &app.microphones) != (&found.0, &found.1) {
                (app.cameras, app.microphones) = found;
                app.show_side();
            }));
        });
    }

    /// Everything goes, and the camera and microphone are let go. The app waits for the next time.
    fn close(&mut self) {
        self.open = false;
        for due in [Due::After, Due::Tip, Due::Rest, Due::Hands, Due::Glide, Due::Lost] {
            self.cancel(due);
        }
        self.tip.close(&mut self.shelf);
        self.side.close(&mut self.shelf);
        self.count.close(&mut self.shelf);
        self.notes.close(&mut self.shelf);
        self.hands.close(&mut self.shelf);
        self.bar.close(&mut self.shelf);
        (self.inside, self.held, self.glide) = (false, None, None);
        self.camera_on.store(false, Ordering::Relaxed);
        self.camera_gone();
        self.stage.hide();
        if let Some(studio) = &self.studio {
            studio.camera(None);
            studio.microphone(None, false);
        }
        self.save();
    }

    /// To another screen.
    fn move_house(&mut self) {
        self.close();
        let display = self.screen().display;
        self.stage.set_display(display.clone());
        let Some(peg) = self.me.get() else { return };
        peg.hide();
        peg.set_display(display);
        peg.show();
        let post = self.post.clone();
        peg.after_committed(move |_, _, _| post(Box::new(|app, _| app.show())));
    }

    fn studio(&mut self) -> &Studio {
        if self.studio.is_none() {
            let (post, frames, on) = (self.post.clone(), self.frames.clone(), self.camera_on.clone());
            let shown = self.camera_seen.clone();
            let number = std::sync::atomic::AtomicU64::new(0);
            self.studio = Some(Studio::new(move |event| match event {
                Event::Camera(frame) => {
                    if !on.load(Ordering::Relaxed) {
                        return;
                    }
                    let frame = Arc::try_unwrap(frame).unwrap_or_else(|f| (*f).clone());
                    let _ = frames.push_bytes(card::bytes(frame), number.fetch_add(1, Ordering::Relaxed) + 1);
                    if !shown.swap(true, Ordering::Relaxed) {
                        post(Box::new(|app, _| {
                            app.seen = true;
                            app.follow();
                        }));
                    }
                }
                event => post(Box::new(move |app, _| app.happened(event))),
            }));
        }
        self.studio.as_ref().expect("the studio")
    }

    /// The next picture of the camera shows the face again.
    fn camera_gone(&mut self) {
        self.seen = false;
        self.camera_seen.store(false, Ordering::Relaxed);
    }

    fn open_devices(&mut self) {
        let wanted = |id: &str| (id != "none").then(|| id.to_owned());
        let s = &self.settings;
        let camera = wanted(&s.camera).filter(|_| s.face.visible);
        let (microphone, system, muted) = (wanted(&s.microphone), s.system_sound, s.muted);
        self.camera_on.store(camera.is_some(), Ordering::Relaxed);
        if camera.is_none() && self.seen {
            self.camera_gone();
            self.follow();
        }
        let studio = self.studio();
        studio.camera(camera);
        studio.microphone(microphone, system);
        studio.mute(muted);
    }

    // Choices --------------------------------------------------------------

    /// Keep the settings, and show them.
    fn changed(&mut self) {
        if !self.due.iter().any(|d| d.0 == Due::Save) {
            self.later(Due::Save, 0.5);
        }
        self.show_bar();
    }

    fn save(&mut self) {
        self.cancel(Due::Save);
        if let Err(why) = self.settings.save() {
            eprintln!("The settings could not be saved. {why}");
        }
    }

    fn change_face(&mut self, face: Face) {
        let visible = self.settings.face.visible;
        self.settings.face = face;
        if !self.due.iter().any(|d| d.0 == Due::Save) {
            self.later(Due::Save, 0.5);
        }
        if visible != self.settings.face.visible {
            self.hands.close(&mut self.shelf);
            if self.open {
                self.open_devices();
            }
        }
        self.draw_face();
    }

    /// The face on the screen follows the choices. With nothing to show, its window is not there.
    fn follow(&mut self) {
        let (settings, size, seen) = (self.settings.clone(), self.screen().size, self.seen);
        let any = self.open && ((seen && settings.face.visible) || settings.record == "area");
        self.stage.update_urgent(move |stage, _| {
            stage.seen = seen;
            stage.follow(&settings, (size.0 as f64, size.1 as f64));
        });
        if any { self.stage.show() } else { self.stage.hide() }
    }

    /// In a recording of one window, the engine draws the face.
    fn draw_face(&mut self) {
        if self.settings.record != "window" || self.studio.is_none() {
            return;
        }
        let on = self.settings.face.visible && self.settings.camera != "none";
        let (face, scale) = (self.settings.face.clone(), self.screen().scale);
        let studio = self.studio();
        studio.face(studio.size().filter(|_| on).map(|size| face::drawn(&face, size, scale)));
    }

    fn mute(&mut self) {
        let s = &mut self.settings;
        if s.microphone == "none" {
            (s.microphone, s.muted) = ("default".into(), false);
        } else {
            s.muted = !s.muted;
        }
        self.changed();
        self.open_devices();
        self.show_side();
    }

    fn choose_area(&mut self) {
        self.close();
        let screen = self.screen();
        let out = self.out.clone();
        let area = self.shelf.app.overlay(move || {
            let mut spec = overlay("send-area", None, KeyPolicy::Exclusive, OverlayInput::All, screen.display, area::view);
            spec.on_key = Some(area::key);
            (spec, area::Area { screen: screen.size, drawn: None, out })
        });
        area.show();
        self.area = Some(area);
    }

    // The bar --------------------------------------------------------------

    /// Would the controls be in the video?
    fn exposed(&self) -> bool {
        !self.private && self.settings.record != "window"
    }

    fn bar_now(&self) -> Bar {
        let planned = self.settings.planned_seconds();
        let left = planned - self.studio.as_ref().map_or(0.0, Studio::seconds);
        let quiet = self.state == State::Recording && self.rested && !self.inside && !self.side.is_open();
        // Right before the first picture, a bar that would be in the video goes away. Not sooner: a screen where
        // nothing moves sends no picture on some desktops, and the bar is what moves.
        let away = self.exposed() && self.state == State::Starting && self.counted && self.armed;
        Bar {
            state: self.state, has_take: self.armed, rewind: self.settings.rewind_seconds as u32, time: self.words.clone(), breath: 0.7 + 0.3 * (self.waited * 5.0).cos(),
            near: planned > 0.0 && left > 0.0 && left <= 30.0, over: planned > 0.0 && left <= 0.0,
            strength: if away || (quiet && self.exposed()) { 0.0 } else if quiet { 0.4 } else { 1.0 },
            held: self.held.is_some_and(|h| h.1), out: self.out.clone(),
        }
    }

    fn show_bar(&mut self) {
        let now = self.bar_now();
        self.bar.update(&mut self.shelf, move |bar| *bar = now);
    }

    fn show_time(&mut self) {
        if self.state == State::Ready {
            return;
        }
        self.later(Due::Time, 0.1);
        // Some desktops only send a picture when something moves, so wait with a small movement.
        let waits = self.state == State::Starting && !self.armed && self.left.0 == 0;
        let moved = waits || self.waited > 0.0;
        self.waited = if waits { self.waited + 0.1 } else { 0.0 };
        let words = send_core::clock(self.studio.as_ref().map_or(0.0, Studio::seconds));
        if words != self.words || moved {
            self.words = words;
            self.show_bar();
        }
    }

    /// The bar is clear again, at once.
    fn wake(&mut self) {
        self.cancel(Due::Rest);
        self.rested = false;
        self.show_bar();
    }

    /// Nobody uses the bar now. It fades after a moment.
    fn rest(&mut self) {
        let wait = if self.exposed() { 0.6 } else { 3.0 };
        self.later(Due::Rest, wait);
    }

    fn nearest(&self, left: bool, y: f32) -> (f32, f32) {
        let (w, h) = self.screen().size;
        (if left { EDGE } else { w - EDGE - bar::WIDE }, y.clamp(EDGE + bar::TIMER, (h - bar::TALL - EDGE).max(EDGE + bar::TIMER)))
    }

    fn bar_place(&self) -> Place {
        (self.at.0 - SHADE, self.at.1 - SHADE - bar::TIMER, bar::WIDE + SHADE * 2.0, bar::TALL + bar::TIMER + SHADE * 2.0)
    }

    fn is_left(&self) -> bool {
        self.at.0 + bar::WIDE / 2.0 < self.screen().size.0 / 2.0
    }

    fn dragged(&mut self, phase: Phase, dx: f32, dy: f32) {
        let (w, h) = self.screen().size;
        match (phase, self.held) {
            (Phase::Down, _) => {
                self.held = Some((self.at, false));
                self.glide = None;
            }
            (Phase::Move, Some((from, moves))) => {
                self.cancel(Due::Lost);
                if !moves && dx.hypot(dy) < 6.0 {
                    return;
                }
                if !moves {
                    self.held = Some((from, true));
                    self.close_tip();
                    self.close_side();
                    self.show_bar();
                }
                // While a button is held, niri and COSMIC see the pointer from the place where the bar was at
                // the press. The others see it from the bar, which moves too.
                let base = if self.shelf.fixed { from } else if self.bar.is_moving() { return } else { self.at };
                self.at = ((base.0 + dx).clamp(0.0, w - bar::WIDE), (base.1 + dy).clamp(bar::TIMER, h - bar::TALL));
                let place = self.bar_place();
                self.bar.put(&mut self.shelf, place);
            }
            (_, Some(_)) => self.drop_bar(),
            _ => {}
        }
    }

    /// Let go: the bar takes the short way to the nearest edge.
    fn drop_bar(&mut self) {
        self.cancel(Due::Lost);
        if !self.held.take().is_some_and(|h| h.1) {
            return;
        }
        self.dropped = Some(Instant::now());
        let (left, to) = (self.is_left(), self.nearest(self.is_left(), self.at.1));
        self.settings.bar.side = if left { "left" } else { "right" }.into();
        self.settings.bar.height = ((to.1 + bar::TALL / 2.0) / self.screen().size.1) as f64;
        self.glide = Some((self.at, to, Instant::now()));
        self.changed();
        self.glide();
    }

    /// The short way to the edge.
    fn glide(&mut self) {
        let Some((from, to, since)) = self.glide else { return };
        let part = if theme::moves() { (since.elapsed().as_secs_f32() / GLIDE).min(1.0) } else { 1.0 };
        let ease = 1.0 - (1.0 - part).powi(3);
        self.at = (from.0 + (to.0 - from.0) * ease, from.1 + (to.1 - from.1) * ease);
        let place = self.bar_place();
        self.bar.put(&mut self.shelf, place);
        if part < 1.0 { self.later(Due::Glide, 0.008) } else { self.glide = None }
    }

    // What opens beside it -------------------------------------------------

    fn open_tip(&mut self) {
        let (name, key) = bar::name(self.tip_for, self.state);
        let key = self.keys.iter().find(|k| k.0 == key).map(|k| k.1.clone());
        let (left, middle) = (self.is_left(), self.at.1 + bar::middle(self.tip_for));
        let x = if left { self.at.0 + bar::WIDE + 10.0 } else { self.at.0 - 10.0 - bar::TIP.0 };
        let place = (x, middle - bar::TIP.1 / 2.0, bar::TIP.0, bar::TIP.1);
        self.tip.open(&mut self.shelf, place, move || Tip { name: name.into(), key, left });
    }

    fn close_tip(&mut self) {
        self.cancel(Due::Tip);
        self.tip.close(&mut self.shelf);
    }

    fn side_now(&mut self) -> Side {
        let takes = if self.page == Page::Takes { send_engine::earlier_takes(&self.settings.takes_folder()) } else { Vec::new() };
        let studio = self.studio();
        let (has_mark, can_undo) = (!studio.markers().is_empty(), studio.can_undo());
        Side {
            page: self.page.clone(), settings: self.settings.clone(), state: self.state, cameras: self.cameras.clone(),
            microphones: self.microphones.clone(), windows: self.windows.clone(),
            screens: self.screens.iter().map(|s| s.name.clone()).collect(), screen: self.screen().name, takes, keys: self.keys.clone(),
            on_niri: keys::on_niri(), has_mark, can_undo, private: !self.exposed(), level: 0.0, out: self.out.clone(),
        }
    }

    fn side_place(&self, tall: f32) -> Place {
        let h = self.screen().size.1;
        let tall = tall.min(h - EDGE * 2.0);
        let middle = self.at.1 + if matches!(self.page, Page::Words(_)) { bar::middle(0) } else { bar::middle(bar::GEAR) };
        let y = (middle - tall / 2.0).clamp(EDGE, h - EDGE - tall);
        let x = if self.is_left() { self.at.0 + bar::WIDE + 14.0 } else { self.at.0 - 14.0 - options::WIDE };
        (x - SHADE, y - SHADE, options::WIDE + SHADE * 2.0, tall + SHADE * 2.0)
    }

    fn open_page(&mut self, page: Page) {
        if !self.open {
            return;
        }
        self.close_tip();
        self.page = page;
        if self.side.is_open() {
            return self.show_side();
        }
        let now = self.side_now();
        let place = self.side_place(options::tall(&now));
        self.side.open(&mut self.shelf, place, move || now);
        self.wake();
    }

    /// The open page follows the choices.
    fn show_side(&mut self) {
        if !self.side.is_open() {
            return;
        }
        let now = self.side_now();
        let place = self.side_place(options::tall(&now));
        self.side.put(&mut self.shelf, place);
        self.side.update(&mut self.shelf, move |side| {
            let level = side.level;
            *side = now;
            side.level = level;
        });
    }

    fn close_side(&mut self) {
        if self.side.is_open() {
            self.side.close(&mut self.shelf);
            self.wake();
            if !self.inside {
                self.rest();
            }
        }
    }

    /// Something the owner must know, with a button to close it.
    fn tell(&mut self, words: &str) {
        self.show();
        self.open_page(Page::Words(words.into()));
    }

    fn middle(&self, (w, h): (f32, f32)) -> OverlayPlacement {
        let (sw, sh) = self.screen().size;
        OverlayPlacement::Rect { x: (sw - w) / 2.0, y: (sh - h) / 2.0, width: w, height: h }
    }

    fn write_notes(&mut self) {
        self.close_side();
        if let Some(open) = self.writing.take() {
            open.close();
        }
        let ((sw, sh), (w, h)) = (self.screen().size, options::WRITING);
        let (display, out, words) = (self.screen().display, self.out.clone(), self.settings.notes.clone());
        let writing = self.shelf.app.overlay(move || {
            let place = Some(((sw - w) / 2.0, (sh - h) / 2.0, w, h));
            let mut spec = overlay("send-notes", place, KeyPolicy::OnDemand, OverlayInput::All, display, options::writing_view);
            spec.on_key = Some(options::writing_key);
            (spec, Writing { words: TextEdit::new(words).with_return_inserts_newline(true), out })
        });
        writing.show();
        writing.request_keys();
        self.writing = Some(writing);
    }

    /// The owner's notes, at the top middle, close to the camera. No video shows them.
    fn show_notes(&mut self) {
        if self.notes.is_open() {
            return self.notes.close(&mut self.shelf);
        }
        let words = self.settings.notes.trim().to_owned();
        let tall = (bar::high(&words, bar::NOTES - 36.0, 15.0) + 32.0).min(self.screen().size.1 * 0.5);
        let place = ((self.screen().size.0 - bar::NOTES) / 2.0 - SHADE, 0.0, bar::NOTES + SHADE * 2.0, tall + SHADE * 2.0);
        self.notes.open(&mut self.shelf, place, move || Notes { words });
    }

    fn open_hands(&mut self) {
        self.cancel(Due::Hands);
        if self.hands.is_open() || !self.open || (self.exposed() && self.state == State::Recording) {
            return;
        }
        let (w, h) = self.screen().size;
        let face = self.settings.face.clone();
        let (x, y) = face.place(w as f64, h as f64, 1.0, face::room(&self.settings));
        let (x, y, size) = (x as f32, y as f32, face.size as f32);
        let (wide, tall) = bar::HANDS;
        let below = y + size + 8.0;
        // Close to the face, so the pointer can go there. Inside it when the screen ends.
        let top = if below + tall + 4.0 <= h { below } else if y - tall - 8.0 >= 4.0 { y - tall - 8.0 } else { y + size - tall - 12.0 };
        let left = (x + size / 2.0 - wide / 2.0).clamp(4.0, w - wide - 4.0);
        let out = self.out.clone();
        self.hands.open(&mut self.shelf, (left - SHADE, top - SHADE, wide + SHADE * 2.0, tall + SHADE * 2.0), move || Hands { face, out });
    }

    // Recording ------------------------------------------------------------

    fn turn(&mut self, state: State) {
        self.state = state;
        match state {
            State::Ready => self.words = "0:00".into(),
            State::Recording if !self.inside => self.rest(),
            _ => self.rested = false,
        }
        if state == State::Recording && self.exposed() {
            self.rested = true;
        }
        if !matches!(self.page, Page::Words(_)) {
            self.side.close(&mut self.shelf);
        }
        self.show_bar();
    }

    fn record(&mut self) {
        if self.state != State::Ready {
            return;
        }
        self.show();
        let settings = self.settings.clone();
        let monitor = if cfg!(target_os = "macos") { self.screen_number().to_string() } else { self.screen().name };
        let target = match (settings.record.as_str(), settings.area) {
            ("area", Some(area)) => Target::Area { monitor, area },
            ("window", _) => match (&self.window, send_engine::windows().is_empty()) {
                (Some(window), _) => Target::Window(window.id.clone()),
                (None, true) => Target::Window(String::new()),
                _ => return self.tell("Choose the window to record first, in Settings."),
            },
            _ => Target::Monitor(monitor),
        };
        self.words = "0:00".into();
        (self.armed, self.counted, self.left) = (false, false, (0, 1.0));
        self.close_tip();
        self.turn(State::Starting);
        let countdown = settings.countdown;
        self.studio().arm(settings, target);
        self.later(Due::Time, 0.1);
        // Where the desktop asks nothing, count while the screen opens. Else count after the answer.
        if !asks() {
            self.count(countdown, 1.0);
        }
    }

    /// Count down in the middle of the screen, then record.
    fn count(&mut self, from: u32, seconds: f64) {
        self.cancel(Due::Go);
        (self.counted, self.left) = (false, (from, seconds));
        self.show_bar();
        self.step();
    }

    fn step(&mut self) {
        if self.state != State::Starting {
            return self.stop_counting();
        }
        let (number, seconds) = self.left;
        if number == 0 {
            self.count.close(&mut self.shelf);
            self.counted = true;
            return self.go_when_ready();
        }
        self.left.0 -= 1;
        self.later(Due::Step, seconds);
        if self.count.is_open() {
            return self.count.update(&mut self.shelf, move |count| count.number = number);
        }
        let ((w, h), size) = (self.screen().size, bar::COUNT);
        self.count.open(&mut self.shelf, ((w - size) / 2.0, (h - size) / 2.0, size, size), move || {
            Count { number, seconds: number as f64 * seconds, left: Live::new([0.0, 1.0]) }
        });
        self.later(Due::Ring, 0.03);
    }

    fn stop_counting(&mut self) {
        self.cancel(Due::Step);
        self.cancel(Due::Go);
        self.counted = false;
        self.count.close(&mut self.shelf);
    }

    fn go_when_ready(&mut self) {
        if self.counted && self.armed {
            self.show_bar();
            // First the number leaves the screen, and a bar that the video would show.
            self.later(Due::Go, if self.exposed() { 0.32 } else { 0.06 });
        }
    }

    fn toggle(&mut self) {
        match self.state {
            State::Recording => {
                self.cancel(Due::Go);
                self.turn(State::Paused);
                self.studio().hold();
            }
            State::Paused => {
                self.turn(State::Recording);
                self.later(Due::Go, if self.exposed() { 0.32 } else { 0.0 });
            }
            _ => {}
        }
    }

    /// Cut back, then 3, 2, 1, and record on. Again during the count goes further back.
    fn back_to(&mut self, how: impl FnOnce(&Studio)) {
        if !matches!(self.state, State::Recording | State::Paused | State::Starting) || !self.armed {
            return;
        }
        self.cancel(Due::Go);
        self.turn(State::Starting);
        how(self.studio());
        self.count(self.settings.countdown.min(3), 0.7);
    }

    fn stop(&mut self) {
        let empty = !self.armed || self.studio().seconds() < 0.05;
        match self.state {
            State::Starting if empty => self.discard(),
            State::Starting | State::Recording | State::Paused => {
                self.stop_counting();
                self.turn(State::Saving);
                self.studio().finish();
            }
            _ => {}
        }
    }

    fn discard(&mut self) {
        self.stop_counting();
        self.studio().discard();
    }

    fn close_card(&mut self) {
        if let Some(card) = self.card.take() {
            card.update(|card, _| send_engine::release(&card.saved.take));
            card.close();
        }
    }

    fn open_card(&mut self, saved: send_engine::Saved) {
        self.close_card();
        let me: Arc<OnceLock<OverlayHandle<Card>>> = Arc::default();
        let line = me.clone();
        let post = Arc::new(move |act: Box<dyn FnOnce(&mut Card, &mut Tx) + Send>| if let Some(card) = line.get() {
            card.update(act);
        });
        let ((sw, sh), (w, h)) = (self.screen().size, card::size(false));
        let (display, out) = (self.screen().display, self.out.clone());
        let card = self.shelf.app.overlay(move || {
            let place = Some(((sw - w) / 2.0, (sh - h) / 2.0, w, h));
            let mut spec = overlay("send-card", place, KeyPolicy::OnDemand, OverlayInput::All, display, card::view);
            spec.on_key = Some(card::key);
            (spec, Card::new(saved, out, post))
        });
        let _ = me.set(card.clone());
        card.show();
        self.card = Some(card);
    }

    fn happened(&mut self, event: Event) {
        match event {
            Event::Camera(_) | Event::Held | Event::Saving => {}
            Event::Level(level) => if self.side.is_open() && self.page == Page::Main {
                self.side.update(&mut self.shelf, move |side| side.level = level);
            },
            Event::Armed => {
                self.armed = true;
                if self.counted {
                    self.go_when_ready();
                } else if asks() {
                    self.count(self.settings.countdown, 1.0);
                } else {
                    self.show_bar();
                }
            }
            Event::Recording => {
                if self.state == State::Starting {
                    self.counted = false;
                    self.turn(State::Recording);
                }
                self.reply(true, "Recording.");
            }
            Event::Saved(saved) => {
                self.armed = false;
                self.turn(State::Ready);
                self.reply(true, &format!("Saved: {}", saved.path.display()));
                self.close();
                self.open_card(saved);
            }
            Event::Discarded => {
                self.armed = false;
                self.stop_counting();
                self.turn(State::Ready);
                self.reply(false, "This take is deleted.");
            }
            Event::Cancelled => {
                self.stop_counting();
                self.turn(State::Ready);
                self.reply(false, "Cancelled.");
            }
            Event::Failed(words) => {
                self.stop_counting();
                self.turn(State::Ready);
                self.reply(false, &words);
                self.tell(&words);
            }
            Event::CameraLost(words) => {
                self.camera_gone();
                self.follow();
                self.tell(&words);
            }
            Event::SoundLost(words) | Event::Notice(words) => {
                if self.state == State::Recording && self.studio().seconds() == 0.0 {
                    self.turn(State::Paused);
                }
                self.tell(&words);
            }
            Event::Restore(kind, value) => {
                self.settings.restore.insert(kind, value.into());
                self.changed();
            }
        }
    }
}
