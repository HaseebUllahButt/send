//! Holds the state and connects the parts. The bar comes first. All slow work starts after it is drawn.

use crate::bar::Bar;
use crate::card::Card;
use crate::face::{self, Stage};
use crate::{keys, place, theme};
use gtk::prelude::*;
use gtk::{gdk, glib};
use send_core::settings::Face;
use send_core::Settings;
use send_engine::{Device, Event, Studio, Target};
use std::cell::{Cell, OnceCell, RefCell};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;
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

pub struct App {
    pub settings: RefCell<Settings>,
    pub state: Cell<State>,
    pub bar: RefCell<Option<Rc<Bar>>>,
    pub stage: RefCell<Option<Rc<Stage>>>,
    pub card: RefCell<Option<Rc<Card>>>,
    studio: OnceCell<Studio>,
    pub devices: RefCell<(Vec<Device>, Vec<Device>)>,
    pub window: RefCell<Option<Device>>, // the window to record, when there is one
    open: Cell<bool>,
    counted: Cell<bool>,
    armed: Cell<bool>,
    round: Cell<u32>, // which countdown is the current one
    save_soon: RefCell<Option<glib::SourceId>>,
    waiting: RefCell<Vec<UnixStream>>, // commands that want an answer when it records or is saved
    main: glib::MainLoop,
}

type Call = (Vec<String>, UnixStream);

fn answer(mut line: UnixStream, good: bool, words: &str) {
    let _ = line.write_all(format!("{}{words}", if good { '+' } else { '-' }).as_bytes());
}

pub fn run(listener: UnixListener, words: Vec<String>) {
    // Plain drawing needs no start-up of the graphics card, and the pictures here are small.
    for (name, value) in [("GSK_RENDERER", "cairo"), ("GDK_DISABLE", "gl,vulkan"), ("GTK_THEME", "Empty")] {
        if env::var_os(name).is_none() {
            // SAFETY: there is only this one thread yet.
            unsafe { env::set_var(name, value) };
        }
    }
    let (send, calls) = async_channel::unbounded::<Call>();
    thread::spawn(move || {
        for line in listener.incoming().flatten() {
            let mut words = String::new();
            let _ = line.set_read_timeout(Some(Duration::from_secs(1)));
            if BufReader::new(&line).read_line(&mut words).is_ok() {
                let words = words.trim_end().split('\x1f').map(Into::into).collect();
                if send.send_blocking((words, line)).is_err() {
                    return;
                }
            }
        }
    });
    place::choose_backend();
    if gtk::init().is_err() {
        eprintln!("Send needs a desktop to show its bar.");
        return;
    }
    glib::set_prgname(Some(crate::ID));
    gtk::Window::set_default_icon_name(crate::ID);
    theme::start();
    let mut settings = Settings::load();
    settings.muted = false; // never start with a silent microphone because of the last time
    let app = Rc::new(App {
        settings: RefCell::new(settings), state: Cell::new(State::Ready), bar: RefCell::default(),
        stage: RefCell::default(), card: RefCell::default(), studio: OnceCell::new(), devices: RefCell::default(),
        window: RefCell::default(), open: Cell::new(false), counted: Cell::new(false), armed: Cell::new(false),
        round: Cell::new(0), save_soon: RefCell::default(), waiting: RefCell::default(),
        main: glib::MainLoop::new(None, false),
    });
    app.show();
    let me = app.clone();
    glib::spawn_future_local(async move {
        while let Ok((words, line)) = calls.recv().await {
            me.call(&words, line);
        }
    });
    if words[0] == "start" {
        app.record();
    }
    app.main.run();
    app.save();
}

/// Does this desktop show its own window to choose a screen?
fn asks() -> bool {
    !keys::on_niri() && env::var_os("WAYLAND_DISPLAY").is_some() && !env::var("SEND_FAKE").is_ok_and(|f| f.contains("screen"))
}

impl App {
    pub fn monitor(&self) -> Option<gdk::Monitor> {
        place::monitor(&self.settings.borrow().monitor)
    }

    // Commands -------------------------------------------------------------

    fn call(self: &Rc<Self>, words: &[String], line: UnixStream) {
        let first = words.first().map_or("open", String::as_str);
        let second = words.get(1).map(String::as_str);
        let state = self.state.get();
        let going = !matches!(state, State::Ready | State::Saving);
        let said = match first {
            "open" => {
                self.show();
                ""
            }
            "go" => {
                match state {
                    State::Ready if self.open.get() => self.record(),
                    State::Ready => self.show(),
                    State::Recording | State::Paused => self.stop(),
                    _ => {}
                }
                ""
            }
            "start" | "wait" | "stop" => {
                match (first, going) {
                    ("start", false) => self.record(),
                    ("stop", true) => self.stop(),
                    ("stop", false) if state != State::Saving => return answer(line, false, "Nothing is recording."),
                    _ => {}
                }
                if first != "stop" && matches!(self.state.get(), State::Recording | State::Paused) {
                    return answer(line, true, "Recording.");
                }
                return self.waiting.borrow_mut().push(line);
            }
            "status" => return answer(line, true, &self.status()),
            "quit" => {
                if state != State::Ready {
                    return answer(line, false, "Send is recording. Stop first.");
                }
                self.main.quit();
                ""
            }
            "mute" => {
                self.mute();
                if self.settings.borrow().muted { "The microphone is muted." } else { "The microphone is on." }
            }
            "face" => {
                self.change_face(|face, _| match second.unwrap_or("hide") {
                    "hide" | "show" => face.visible = !face.visible,
                    "mirror" => face.mirror = !face.mirror,
                    shape @ ("circle" | "rounded" | "square") => face.shape = shape.into(),
                    corner => face.corner = face::CORNERS.iter().find(|c| c.0 == corner).map(|c| c.0.into()).or(face.corner.take()),
                });
                ""
            }
            _ if !going => return answer(line, false, "Nothing is recording."),
            "pause" if state == State::Recording => {
                self.toggle();
                "Paused."
            }
            "resume" if state == State::Paused => {
                self.toggle();
                "Recording."
            }
            "pause" | "resume" => "",
            "toggle" => {
                self.toggle();
                if self.state.get() == State::Paused { "Paused." } else { "Recording." }
            }
            "rewind" => {
                match second {
                    Some("mark") => match self.studio().markers().last() {
                        Some(at) => self.back_to(|studio| studio.rewind_to(*at)),
                        None => return answer(line, false, "There is no mark yet."),
                    },
                    Some(text) => match text.parse() {
                        Ok(seconds) => self.rewind(Some(seconds)),
                        Err(_) => return answer(line, false, "Say how many seconds, such as: send rewind 10"),
                    },
                    None => self.rewind(None),
                }
                ""
            }
            "undo" => {
                self.undo();
                ""
            }
            "mark" => {
                self.mark();
                "Marked."
            }
            "retry" => {
                self.retry();
                ""
            }
            "discard" => {
                self.discard();
                "This take is deleted."
            }
            _ => return answer(line, false, "Send does not know that. Try: send help"),
        };
        answer(line, true, said);
    }

    fn status(&self) -> String {
        let time = self.studio.get().map_or(0.0, Studio::seconds);
        match self.state.get() {
            State::Ready => "Nothing is recording.".into(),
            state => format!("{} {}", format!("{state:?}").to_lowercase(), send_core::clock(time)),
        }
    }

    fn reply(&self, good: bool, words: &str) {
        for line in self.waiting.take() {
            answer(line, good, words);
        }
    }

    // Opening and closing --------------------------------------------------

    /// The bar, then everything else.
    pub fn show(self: &Rc<Self>) {
        if let Some(card) = self.card.take() {
            card.close();
        }
        if self.open.replace(true) {
            return;
        }
        let bar = self.bar.borrow().clone();
        let bar = bar.unwrap_or_else(|| {
            let bar = Bar::new(self);
            self.bar.replace(Some(bar.clone()));
            bar
        });
        bar.show_state(self.state.get());
        bar.show();
        let me = self.clone();
        bar.when_drawn(move || me.after_bar());
    }

    fn after_bar(self: &Rc<Self>) {
        if let Ok(start) = env::var("SEND_TIMES") {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
            println!("bar drawn after {} ms", now as i64 - start.parse::<i64>().unwrap_or(0));
        }
        let first = self.studio.get().is_none();
        self.studio().warm();
        if !self.open.get() {
            return;
        }
        if self.stage.borrow().is_none() {
            let stage = Stage::new(self);
            self.stage.replace(Some(stage));
        }
        self.open_devices();
        self.look_for_devices();
        if first {
            theme::ask_portal();
            let settings = self.settings.borrow().clone();
            let (send, saved) = async_channel::bounded(1);
            thread::spawn(move || send.send_blocking(send_engine::recover(&settings)));
            let me = self.clone();
            glib::spawn_future_local(async move {
                if let Ok(Some(path)) = saved.recv().await.map(|v| v.first().cloned()) {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    me.tell(&format!("The last recording did not end properly. It was saved as {name}"));
                }
            });
        }
    }

    fn look_for_devices(self: &Rc<Self>) {
        let (send, found) = async_channel::bounded(1);
        thread::spawn(move || send.send_blocking((send_engine::cameras(), send_engine::microphones())));
        let me = self.clone();
        glib::spawn_future_local(async move {
            if let Ok(found) = found.recv().await {
                me.devices.replace(found);
            }
        });
    }

    /// Everything goes, and the camera and microphone are let go. The app waits for the next time.
    pub fn close(self: &Rc<Self>) {
        self.open.set(false);
        if let Some(bar) = &*self.bar.borrow() {
            bar.hide();
        }
        if let Some(stage) = self.stage.take() {
            stage.close();
        }
        if let Some(studio) = self.studio.get() {
            studio.camera(None);
            studio.microphone(None, false);
        }
        self.save();
    }

    pub fn studio(self: &Rc<Self>) -> &Studio {
        self.studio.get_or_init(|| {
            let (send, events) = async_channel::unbounded();
            let newest = Arc::new(Mutex::new(None));
            let slot = newest.clone();
            let studio = Studio::new(move |event| {
                if let Event::Camera(frame) = event {
                    // One picture waits at most. A slow screen never builds a queue.
                    if slot.lock().unwrap().replace(frame).is_none() {
                        let _ = send.try_send(None);
                    }
                } else {
                    let _ = send.try_send(Some(event));
                }
            });
            let me = Rc::downgrade(self);
            glib::spawn_future_local(async move {
                while let Ok(event) = events.recv().await {
                    let Some(app) = me.upgrade() else { return };
                    match event {
                        Some(event) => app.happened(event),
                        None => {
                            let frame = newest.lock().unwrap().take();
                            if let (Some(stage), Some(frame)) = (&*app.stage.borrow(), frame) {
                                stage.picture(Some(&frame));
                            }
                        }
                    }
                }
            });
            studio
        })
    }

    pub fn open_devices(self: &Rc<Self>) {
        let settings = self.settings.borrow();
        let studio = self.studio();
        let wanted = |id: &str| (id != "none").then(|| id.to_owned());
        studio.camera(wanted(&settings.camera).filter(|_| settings.face.visible));
        studio.microphone(wanted(&settings.microphone), settings.system_sound);
        studio.mute(settings.muted);
        if (settings.camera == "none" || !settings.face.visible) && let Some(stage) = &*self.stage.borrow() {
            stage.picture(None);
        }
    }

    // Choices --------------------------------------------------------------

    /// Change the settings and keep them.
    pub fn change(self: &Rc<Self>, what: impl FnOnce(&mut Settings)) {
        what(&mut self.settings.borrow_mut());
        if let Some(bar) = &*self.bar.borrow() {
            bar.show_choices();
        }
        if self.save_soon.borrow().is_none() {
            let me = self.clone();
            self.save_soon.replace(Some(glib::timeout_add_local_once(Duration::from_millis(500), move || {
                me.save_soon.take();
                me.save();
            })));
        }
    }

    fn save(&self) {
        if let Err(why) = self.settings.borrow().save() {
            eprintln!("The settings could not be saved. {why}");
        }
    }

    pub fn change_face(self: &Rc<Self>, what: impl FnOnce(&mut Face, [f64; 4])) {
        let was = self.settings.borrow().face.visible;
        self.change(|s| {
            let room = face::room(s);
            what(&mut s.face, room);
        });
        if was != self.settings.borrow().face.visible && self.open.get() {
            self.open_devices();
        }
        if let Some(stage) = &*self.stage.borrow() {
            stage.changed();
        }
        self.draw_face();
    }

    /// In a recording of one window, the engine draws the face.
    fn draw_face(self: &Rc<Self>) {
        let settings = self.settings.borrow();
        if settings.record != "window" || self.studio.get().is_none() {
            return;
        }
        let studio = self.studio();
        let on = settings.face.visible && settings.camera != "none";
        let scale = self.monitor().map_or(1.0, |m| m.scale());
        studio.face(studio.size().filter(|_| on).map(|size| face::drawn(&settings.face, size, scale)));
    }

    /// True when there is a take to go back in, also during the countdown after a rewind.
    pub fn has_take(&self) -> bool {
        self.armed.get()
    }

    pub fn camera_on_off(self: &Rc<Self>) {
        let on = { let s = self.settings.borrow(); s.camera != "none" && s.face.visible };
        self.change(|s| {
            s.camera = if on { "none" } else { "auto" }.into();
            s.face.visible = true;
        });
        self.open_devices();
    }

    pub fn mute(self: &Rc<Self>) {
        self.change(|s| {
            if s.microphone == "none" {
                (s.microphone, s.muted) = ("default".into(), false);
            } else {
                s.muted = !s.muted;
            }
        });
        self.open_devices();
    }

    /// Another screen or area: the face and the bar move there.
    pub fn changed_place(self: &Rc<Self>) {
        if let Some(stage) = self.stage.take() {
            stage.close();
        }
        if let Some(bar) = self.bar.take() {
            bar.close_for_good();
        }
        self.open.set(false);
        self.show();
    }

    pub fn tell(self: &Rc<Self>, words: &str) {
        self.show();
        if let Some(bar) = &*self.bar.borrow() {
            bar.tell(words);
        }
    }

    // Recording ------------------------------------------------------------

    fn turn(self: &Rc<Self>, state: State) {
        self.state.set(state);
        if let Some(bar) = &*self.bar.borrow() {
            bar.show_state(state);
        }
    }

    pub fn record(self: &Rc<Self>) {
        if self.state.get() != State::Ready {
            return;
        }
        self.show();
        let settings = self.settings.borrow().clone();
        let monitor = self.monitor().and_then(|m| m.connector()).map(Into::into).unwrap_or_default();
        let target = match (settings.record.as_str(), settings.area) {
            ("area", Some(area)) => Target::Area { monitor, area },
            ("window", _) => match (&*self.window.borrow(), send_engine::windows().is_empty()) {
                (Some(window), _) => Target::Window(window.id.clone()),
                (None, true) => Target::Window(String::new()),
                _ => return self.tell("Choose the window to record first, in Settings."),
            },
            _ => Target::Monitor(monitor),
        };
        self.turn(State::Starting);
        self.armed.set(false);
        self.counted.set(false);
        self.studio().arm(settings.clone(), target);
        if let Some(bar) = &*self.bar.borrow() {
            bar.show_time(0.0, 0.0);
        }
        // Where the desktop asks nothing, count while the screen opens. Else count after the answer.
        if !asks() {
            self.count(settings.countdown, 1.0);
        }
    }

    /// Count down in the middle of the screen, then record.
    fn count(self: &Rc<Self>, from: u32, seconds: f64) {
        let round = self.round.get() + 1;
        self.round.set(round);
        self.counted.set(false);
        self.step(from, seconds, round);
    }

    fn step(self: &Rc<Self>, left: u32, seconds: f64, round: u32) {
        if self.round.get() != round || self.state.get() != State::Starting {
            return;
        }
        if let Some(bar) = &*self.bar.borrow() {
            bar.count(left, seconds);
        }
        if left == 0 {
            self.counted.set(true);
            return self.go_when_ready();
        }
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_secs_f64(seconds), move || me.step(left - 1, seconds, round));
    }

    fn stop_counting(&self) {
        self.round.set(self.round.get() + 1);
        if let Some(bar) = &*self.bar.borrow() {
            bar.count(0, 1.0);
        }
    }

    fn go_when_ready(self: &Rc<Self>) {
        if self.counted.get() && self.armed.get() {
            self.counted.set(false);
            self.draw_face();
            self.studio().go();
        }
    }

    pub fn toggle(self: &Rc<Self>) {
        match self.state.get() {
            State::Recording => {
                self.turn(State::Paused);
                self.studio().hold();
            }
            State::Paused => {
                self.turn(State::Recording);
                self.studio().go();
            }
            _ => {}
        }
    }

    /// Cut back, then 3, 2, 1, and record on. Again during the count goes further back.
    fn back_to(self: &Rc<Self>, how: impl FnOnce(&Studio)) {
        if !matches!(self.state.get(), State::Recording | State::Paused | State::Starting) || !self.armed.get() {
            return;
        }
        self.turn(State::Starting);
        how(self.studio());
        let from = self.settings.borrow().countdown.min(3);
        self.count(from, 0.7);
    }

    pub fn rewind(self: &Rc<Self>, seconds: Option<f64>) {
        let seconds = seconds.unwrap_or(self.settings.borrow().rewind_seconds);
        self.back_to(|studio| studio.rewind(seconds));
    }

    pub fn rewind_to_mark(self: &Rc<Self>) {
        if let Some(at) = self.studio().markers().last().copied() {
            self.back_to(|studio| studio.rewind_to(at));
        }
    }

    pub fn retry(self: &Rc<Self>) {
        self.back_to(Studio::retry);
    }

    pub fn undo(self: &Rc<Self>) {
        self.back_to(Studio::undo);
    }

    pub fn mark(self: &Rc<Self>) {
        self.studio().mark();
    }

    pub fn stop(self: &Rc<Self>) {
        match self.state.get() {
            State::Starting if !self.armed.get() || self.studio().seconds() < 0.05 => self.discard(),
            State::Starting | State::Recording | State::Paused => {
                self.stop_counting();
                self.turn(State::Saving);
                self.studio().finish();
            }
            _ => {}
        }
    }

    pub fn discard(self: &Rc<Self>) {
        self.stop_counting();
        self.studio().discard();
    }

    fn follow_time(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(100), move || {
            let Some(app) = me.upgrade().filter(|a| a.state.get() != State::Ready) else { return glib::ControlFlow::Break };
            if let Some(bar) = &*app.bar.borrow() {
                bar.show_time(app.studio().seconds(), app.settings.borrow().planned_seconds());
            }
            glib::ControlFlow::Continue
        });
    }

    fn happened(self: &Rc<Self>, event: Event) {
        let state = self.state.get();
        match event {
            Event::Camera(_) => {}
            Event::Level(level) => if let Some(bar) = &*self.bar.borrow() { bar.level(level) },
            Event::Armed => {
                self.armed.set(true);
                self.follow_time();
                if self.counted.get() {
                    self.go_when_ready();
                } else if asks() {
                    self.count(self.settings.borrow().countdown, 1.0);
                }
            }
            Event::Recording => {
                self.turn(State::Recording);
                self.reply(true, "Recording.");
            }
            Event::Held => {}
            Event::Saving => {}
            Event::Saved(saved) => {
                self.armed.set(false);
                self.turn(State::Ready);
                self.reply(true, &format!("Saved: {}", saved.path.display()));
                self.close();
                let old = self.card.take();
                if let Some(card) = old {
                    card.close();
                }
                let card = Card::new(self, saved);
                self.card.replace(Some(card));
            }
            Event::Discarded => {
                self.armed.set(false);
                self.turn(State::Ready);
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
                if let Some(stage) = &*self.stage.borrow() {
                    stage.picture(None);
                }
                self.tell(&words);
            }
            Event::SoundLost(words) | Event::Notice(words) => {
                if state == State::Recording && self.studio().seconds() == 0.0 {
                    self.turn(State::Paused);
                }
                self.tell(&words);
            }
            Event::Restore(kind, value) => self.change(|s| {
                s.restore.insert(kind, value.into());
            }),
        }
    }
}
