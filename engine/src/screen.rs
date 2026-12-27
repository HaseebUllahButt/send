//! Gets the picture of the screen, in the best way each desktop allows.
//!
//! niri      asks niri directly, with no question on the screen
//! Wayland   asks the desktop portal, which shows its own window to pick a screen
//! X11       reads the screen

use crate::pipe::{Gate, Pipeline, Said, has, now};
use crate::recorder::Latest;
use crate::{Target, x11};
use gio::prelude::*;
use glib::{Variant, VariantDict};
use gst::prelude::*;
use serde_json::Value;
use std::env;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Fake,
    Niri,
    Portal,
    X11,
    Mac,
}

pub fn kind() -> Kind {
    let set = |name| env::var_os(name).is_some_and(|v| !v.is_empty());
    if env::var("SEND_FAKE").is_ok_and(|v| v.contains("screen")) {
        Kind::Fake
    } else if cfg!(target_os = "macos") {
        Kind::Mac
    } else if !set("WAYLAND_DISPLAY") {
        Kind::X11
    } else if set("NIRI_SOCKET") {
        Kind::Niri
    } else {
        Kind::Portal
    }
}

pub enum NoScreen {
    /// The person closed the picker.
    Cancelled,
    Failed(String),
}

impl<T: std::fmt::Display> From<T> for NoScreen {
    fn from(error: T) -> Self {
        NoScreen::Failed(error.to_string())
    }
}

type Result<T> = std::result::Result<T, NoScreen>;

/// Ask niri one question, such as "Windows". Gives the answer without its wrapping.
pub fn niri(question: &str) -> Option<Value> {
    let mut link = UnixStream::connect(env::var_os("NIRI_SOCKET")?).ok()?;
    link.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    writeln!(link, "\"{question}\"").ok()?;
    let mut line = String::new();
    BufReader::new(link).read_line(&mut line).ok()?;
    let mut answer: Value = serde_json::from_str(&line).ok()?;
    Some(answer.get_mut("Ok")?.get_mut(question)?.take())
}

/// One connection, kept open. An answer goes to the connection that asked.
fn bus() -> Result<gio::DBusConnection> {
    static BUS: Mutex<Option<gio::DBusConnection>> = Mutex::new(None);
    let mut kept = BUS.lock().unwrap();
    match &*kept {
        Some(bus) if !bus.is_closed() => Ok(bus.clone()),
        _ => {
            let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
            Ok(kept.insert(bus).clone())
        }
    }
}

const NIRI: &str = "org.gnome.Mutter.ScreenCast";
const DESKTOP: &str = "org.freedesktop.portal.Desktop";
const PORTAL: &str = "/org/freedesktop/portal/desktop";
const CAST: &str = "org.freedesktop.portal.ScreenCast";

enum Stream {
    Plain(String),
    Niri { session: String, node: u32 },
    Portal { session: String, node: u32, fd: OwnedFd, restore: Option<String> },
}

fn tuple(values: impl IntoIterator<Item = Variant>) -> Variant {
    Variant::tuple_from_iter(values)
}

fn options(values: &[(&str, Variant)]) -> Variant {
    let dict = VariantDict::new(None);
    for (key, value) in values {
        dict.insert_value(key, value);
    }
    dict.end()
}

fn call(to: &str, path: &str, interface: &str, method: &str, args: Option<Variant>) -> Result<Variant> {
    let none = gio::Cancellable::NONE;
    Ok(bus()?.call_sync(Some(to), path, interface, method, args.as_ref(), None, gio::DBusCallFlags::NONE, 10000, none)?)
}

/// The object path or text in this place of an answer.
fn text(answer: &Variant, place: usize) -> Result<String> {
    answer.try_child_value(place).and_then(|v| v.str().map(str::to_owned)).ok_or("The desktop gave a strange answer.".into())
}

/// Do `ask`, then wait for this signal. Gives the contents of the signal.
fn wait_for(
    sender: &str, interface: &str, member: &str, path: &str, limit: Duration, ask: impl FnOnce() -> Result<()>,
) -> Result<Option<Variant>> {
    let context = glib::MainContext::new();
    context
        .with_thread_default(|| {
            let answer: Arc<Mutex<Option<Option<Variant>>>> = Arc::default();
            let to = answer.clone();
            let _watch = bus()?.subscribe_to_signal(
                Some(sender), Some(interface), Some(member), Some(path), None, gio::DBusSignalFlags::NONE,
                move |signal| *to.lock().unwrap() = Some(Some(signal.parameters.clone())),
            );
            ask()?;
            let to = answer.clone();
            let timer = glib::timeout_source_new(limit, None, glib::Priority::DEFAULT, move || {
                to.lock().unwrap().get_or_insert(None);
                glib::ControlFlow::Break
            });
            timer.attach(Some(&context));
            while answer.lock().unwrap().is_none() {
                context.iteration(true);
            }
            timer.destroy();
            let answer = answer.lock().unwrap().take().flatten();
            Ok(answer)
        })
        .map_err(|e| NoScreen::Failed(e.to_string()))?
}

/// A portal question. The answer comes later, as a signal.
fn ask_portal(method: &str, limit: u64, args: impl FnOnce(Variant) -> Variant) -> Result<VariantDict> {
    let token = format!("send{}", glib::uuid_string_random().replace('-', ""));
    let me = bus()?.unique_name().ok_or("There is no message bus.")?;
    let path = format!("{PORTAL}/request/{}/{token}", me.trim_start_matches(':').replace('.', "_"));
    let answer = wait_for(DESKTOP, "org.freedesktop.portal.Request", "Response", &path, Duration::from_secs(limit), || {
        call(DESKTOP, PORTAL, CAST, method, Some(args(token.to_variant()))).map(drop)
    })?;
    let refused = "The desktop did not share the screen.";
    let answer = answer.ok_or(refused)?;
    match answer.child_value(0).get::<u32>() {
        Some(0) => Ok(VariantDict::new(Some(&answer.child_value(1)))),
        Some(1) => Err(NoScreen::Cancelled),
        _ => Err(refused.into()),
    }
}

impl Stream {
    fn open(kind: Kind, target: &Target, restore: Option<String>) -> Result<Stream> {
        match kind {
            Kind::Fake => Ok(Stream::Plain(
                "videotestsrc is-live=true pattern=ball ! video/x-raw,width=1920,height=1080,framerate=30/1".into(),
            )),
            Kind::Niri => Self::niri(target),
            Kind::Portal => Self::portal(target, restore),
            // The name of a screen is its number here.
            Kind::Mac => {
                let screen = match target {
                    Target::Window(_) => return Err("A Mac can record the whole screen or an area.".into()),
                    Target::Monitor(name) | Target::Area { monitor: name, .. } => name.parse::<u32>(),
                };
                let screen = screen.map_or(String::new(), |number| format!("device-index={number}"));
                Ok(Stream::Plain(format!("avfvideosrc capture-screen=true capture-screen-cursor=true {screen}")))
            }
            Kind::X11 => {
                let place = match target {
                    Target::Window(id) => format!("xid={}", id.parse::<u32>().map_err(|_| "Choose the window first.")?),
                    Target::Monitor(name) | Target::Area { monitor: name, .. } => match x11::monitor(name) {
                        Ok(Some([x, y, w, h])) => format!("startx={x} starty={y} endx={} endy={}", x + w - 1, y + h - 1),
                        _ => String::new(),
                    },
                };
                Ok(Stream::Plain(format!("ximagesrc use-damage=false show-pointer=true {place}")))
            }
        }
    }

    fn niri(target: &Target) -> Result<Stream> {
        let session = call(NIRI, "/org/gnome/Mutter/ScreenCast", NIRI, "CreateSession", Some(tuple([options(&[])])))?;
        let session = text(&session, 0)?;
        let part = format!("{NIRI}.Session");
        let cursor = ("cursor-mode", 1u32.to_variant());
        let stream = match target {
            Target::Window(id) => {
                let id: u64 = id.parse().map_err(|_| "Choose the window to record first.")?;
                let what = options(&[cursor, ("window-id", id.to_variant())]);
                call(NIRI, &session, &part, "RecordWindow", Some(tuple([what])))?
            }
            Target::Monitor(name) | Target::Area { monitor: name, .. } => {
                let name = if name.is_empty() {
                    let all = niri("Outputs").ok_or("niri does not answer.")?;
                    let first = all.as_object().and_then(|o| o.iter().find(|(_, v)| !v["logical"].is_null()));
                    first.ok_or("There is no screen.")?.0.clone()
                } else {
                    name.clone()
                };
                call(NIRI, &session, &part, "RecordMonitor", Some(tuple([name.to_variant(), options(&[cursor])])))?
            }
        };
        let stream = text(&stream, 0)?;
        let node = wait_for(NIRI, &format!("{NIRI}.Stream"), "PipeWireStreamAdded", &stream, Duration::from_secs(4), || {
            call(NIRI, &session, &part, "Start", None).map(drop)
        })?;
        let node = node.and_then(|n| n.child_value(0).get::<u32>());
        let Some(node) = node else {
            let _ = call(NIRI, &session, &part, "Stop", None);
            return Err("niri did not share the screen.".into());
        };
        Ok(Stream::Niri { session, node })
    }

    fn portal(target: &Target, restore: Option<String>) -> Result<Stream> {
        let made = ask_portal("CreateSession", 30, |token| {
            let name = format!("send{}", glib::uuid_string_random().replace('-', ""));
            tuple([options(&[("handle_token", token), ("session_handle_token", name.to_variant())])])
        })?;
        let session = made.lookup::<String>("session_handle").ok().flatten();
        let session = session.ok_or("The desktop did not share the screen.")?;
        let modes = tuple([CAST.to_variant(), "AvailableCursorModes".to_variant()]);
        let modes = call(DESKTOP, PORTAL, "org.freedesktop.DBus.Properties", "Get", Some(modes));
        let modes = modes.ok().and_then(|m| m.child_value(0).as_variant()).and_then(|m| m.get::<u32>()).unwrap_or(0);
        let path = glib::variant::ObjectPath::try_from(session.clone()).map_err(|_| "strange session")?.to_variant();
        let window = matches!(target, Target::Window(_));
        ask_portal("SelectSources", 30, |token| {
            let mut wanted = vec![
                ("handle_token", token),
                ("types", if window { 2u32 } else { 1 }.to_variant()),
                ("multiple", false.to_variant()),
                ("persist_mode", 2u32.to_variant()),
            ];
            if modes & 2 != 0 {
                wanted.push(("cursor_mode", 2u32.to_variant()));
            }
            if let Some(restore) = &restore {
                wanted.push(("restore_token", restore.to_variant()));
            }
            tuple([path.clone(), options(&wanted)])
        })?;
        let shared = ask_portal("Start", 300, |token| {
            tuple([path.clone(), "".to_variant(), options(&[("handle_token", token)])])
        })?;
        let restore = shared.lookup::<String>("restore_token").ok().flatten();
        let streams = shared.lookup_value("streams", None).ok_or("The desktop shared no screen.")?;
        let first = streams.try_child_value(0).ok_or("The desktop shared no screen.")?;
        let node = first.child_value(0).get::<u32>().ok_or("The desktop shared no screen.")?;
        let fd = Self::remote(&session)?;
        Ok(Stream::Portal { session, node, fd, restore })
    }

    fn remote(session: &str) -> Result<OwnedFd> {
        let path = glib::variant::ObjectPath::try_from(session.to_owned()).map_err(|_| "strange session")?;
        let args = tuple([path.to_variant(), options(&[])]);
        let (reply, list) = bus()?.call_with_unix_fd_list_sync(
            Some(DESKTOP), PORTAL, CAST, "OpenPipeWireRemote", Some(&args), None, gio::DBusCallFlags::NONE, 10000,
            gio::UnixFDList::NONE, gio::Cancellable::NONE,
        )?;
        let place = reply.child_value(0).get::<glib::variant::Handle>().map_or(0, |h| h.0);
        Ok(list.ok_or("The desktop shared no screen.")?.get(place)?)
    }

    fn source(&self) -> String {
        // With fewer than four buffers some desktops run out, and the picture freezes.
        match self {
            Stream::Plain(source) => source.clone(),
            Stream::Niri { node, .. } => format!("pipewiresrc min-buffers=4 path={node}"),
            Stream::Portal { node, fd, .. } => format!("pipewiresrc min-buffers=4 fd={} path={node}", fd.as_raw_fd()),
        }
    }

    /// The same screen, opened again. The saved permission means no question is asked.
    fn again(self, kind: Kind, target: &Target) -> Result<Stream> {
        match self {
            Stream::Plain(_) => Ok(self),
            Stream::Portal { session, node, restore: None, .. } => {
                let fd = Self::remote(&session)?;
                Ok(Stream::Portal { session, node, fd, restore: None })
            }
            _ => {
                let restore = self.restore();
                self.close();
                Self::open(kind, target, restore)
            }
        }
    }

    fn restore(&self) -> Option<String> {
        match self {
            Stream::Portal { restore, .. } => restore.clone(),
            _ => None,
        }
    }

    fn close(self) {
        let _ = match &self {
            Stream::Plain(_) => return,
            Stream::Niri { session, .. } => call(NIRI, session, &format!("{NIRI}.Session"), "Stop", None),
            Stream::Portal { session, .. } => call(DESKTOP, session, "org.freedesktop.portal.Session", "Close", None),
        };
    }
}

/// Compressed picture layouts are listed by some Intel drivers but cannot be read back.
/// These ones always can: Intel Y, 4 and X tiles, then plain rows.
fn simple_layouts() -> String {
    let mut all = Vec::new();
    for layout in [":0x0100000000000002", ":0x0100000000000009", ":0x0100000000000001", ""] {
        for code in ["XR24", "AR24", "XB24", "AB24"] {
            all.push(format!("{code}{layout}"));
        }
    }
    format!("video/x-raw(memory:DMABuf),format=DMA_DRM,drm-format=(string){{{}}}", all.join(","))
}

/// Ways to read the picture, best first. Each one is tried until a frame arrives.
fn routes(kind: Kind, fps: u32) -> Vec<String> {
    let plain = "video/x-raw ! videoconvert".to_owned();
    match kind {
        Kind::Fake => return vec!["videoconvert".into()],
        Kind::X11 | Kind::Mac => return vec![format!("video/x-raw,framerate={fps}/1 ! videoconvert")],
        _ => {}
    }
    let mut found = Vec::new();
    let desktop = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    if ["sway", "wlroots", "river", "labwc", "wayfire"].iter().any(|name| desktop.contains(name)) {
        // Their portal can crash, most of all when it shares graphics memory. It starts again by itself.
        found.extend([plain.clone(), plain.clone(), plain.clone()]);
    }
    if has("glupload") {
        let to_nv12 = "glupload ! glcolorconvert ! video/x-raw(memory:GLMemory),format=NV12 ! gldownload";
        found.push(format!("{} ! {to_nv12}", simple_layouts()));
        found.push(format!("video/x-raw(memory:DMABuf) ! {to_nv12}"));
    }
    if has("vapostproc") {
        found.push("video/x-raw(memory:DMABuf) ! vapostproc ! video/x-raw,format=NV12".into());
    }
    if !found.contains(&plain) {
        found.push(plain);
    }
    found
}

/// Keeps the newest picture of the screen ready in `latest`.
pub struct Capture {
    inner: Arc<Inner>,
}

struct Inner {
    kind: Kind,
    target: Target,
    tallest: u32,
    size: Mutex<Option<(u32, u32)>>, // known when the first picture arrives
    latest: Latest,
    first: Gate,
    line: Mutex<Option<Arc<Pipeline>>>,
    stream: Mutex<Option<Stream>>,
    route: Mutex<String>,
    /// The last permission, for when the stream itself is gone.
    restore: Mutex<Option<String>>,
    ready: AtomicBool,
    closed: AtomicBool,
    breaks: Mutex<Vec<f64>>,
    lost: Box<dyn Fn(String) + Send + Sync>,
}

impl Capture {
    /// Opens the screen and waits for the first picture. `tallest`: the most lines, or 0 for the real size.
    pub fn open(
        target: Target, tallest: u32, fps: u32, restore: Option<String>, lost: impl Fn(String) + Send + Sync + 'static,
    ) -> Result<Capture> {
        crate::pipe::init()?;
        let kind = kind();
        let stream = Stream::open(kind, &target, restore)?;
        let inner = Arc::new(Inner {
            kind,
            target,
            tallest,
            size: Mutex::default(),
            latest: Arc::default(),
            first: Gate::default(),
            line: Mutex::default(),
            stream: Mutex::new(Some(stream)),
            route: Mutex::default(),
            restore: Mutex::default(),
            ready: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            breaks: Mutex::default(),
            lost: Box::new(lost),
        });
        let mut problem = String::new();
        for route in routes(kind, fps) {
            let tried = inner.clone().start(&route).map(|line| {
                let good = inner.first.wait(Duration::from_secs(5)) && line.error().is_none();
                if !good {
                    problem = line.error().unwrap_or_default();
                    line.stop(Duration::from_secs(2));
                }
                good
            });
            match tried {
                Ok(true) => {
                    *inner.route.lock().unwrap() = route;
                    inner.ready.store(true, SeqCst);
                    return Ok(Capture { inner });
                }
                Ok(false) => {}
                Err(error) => problem = error,
            }
            eprintln!("send: this way to read the screen did not work: {route}. {problem}");
            for _ in 0..4 {
                thread::sleep(Duration::from_millis(250));
                match inner.again() {
                    Ok(()) => break,
                    Err(NoScreen::Failed(error)) => problem = error,
                    Err(cancelled) => {
                        inner.close();
                        return Err(cancelled);
                    }
                }
            }
        }
        inner.close();
        Err(format!("No picture came from the screen. {problem}").trim().to_owned().into())
    }

    pub fn size(&self) -> (u32, u32) {
        self.inner.size.lock().unwrap().unwrap_or((16, 16))
    }

    pub fn latest(&self) -> Latest {
        self.inner.latest.clone()
    }

    /// The permission to open this screen again without a question.
    pub fn restore(&self) -> Option<String> {
        self.inner.stream.lock().unwrap().as_ref().and_then(Stream::restore)
    }

    pub fn close(self) {
        self.inner.close();
    }
}

impl Inner {
    fn close(&self) {
        self.closed.store(true, SeqCst);
        if let Some(line) = self.line.lock().unwrap().take() {
            line.stop(Duration::from_secs(2));
        }
        if let Some(stream) = self.stream.lock().unwrap().take() {
            stream.close();
        }
    }

    fn again(&self) -> Result<()> {
        let old = self.stream.lock().unwrap().take();
        let fresh = match old {
            Some(old) => {
                if let Some(restore) = old.restore() {
                    *self.restore.lock().unwrap() = Some(restore);
                }
                old.again(self.kind, &self.target)
            }
            None => Stream::open(self.kind, &self.target, self.restore.lock().unwrap().clone()),
        }?;
        *self.stream.lock().unwrap() = Some(fresh);
        Ok(())
    }

    fn caps(&self) -> String {
        let fixed = self.size.lock().unwrap().map_or(String::new(), |(w, h)| format!("width={w},height={h},"));
        format!("video/x-raw,format=NV12,{fixed}pixel-aspect-ratio=1/1,colorimetry=bt709")
    }

    fn start(self: Arc<Self>, route: &str) -> std::result::Result<Arc<Pipeline>, String> {
        let source = self.stream.lock().unwrap().as_ref().map(Stream::source).ok_or("The screen is closed.")?;
        let crop = if let Target::Area { area, .. } = &self.target { Some(*area) } else { None };
        let cropper = if crop.is_some() { "videocrop name=crop ! " } else { "" };
        self.first.set(false);
        let me = Arc::downgrade(&self);
        let line = Pipeline::new(
            &format!(
                "{source} ! {route} ! {cropper}\
                 videoconvertscale name=fit add-borders=true method=bilinear n-threads=2 ! \
                 capsfilter name=size caps=\"{}\" ! \
                 appsink name=out sync=false max-buffers=1 drop=true enable-last-sample=false",
                self.caps()
            ),
            move |said| {
                if let (Said::Error(text), Some(me)) = (said, me.upgrade()) {
                    if me.ready.load(SeqCst) {
                        me.broke(text);
                    } else {
                        me.first.set(true); // no need to wait longer, this way does not work
                    }
                }
            },
        )?;
        let shape = |info: &gst::PadProbeInfo| match info.event().map(|e| e.view()) {
            Some(gst::EventView::Caps(caps)) => {
                let shape = caps.caps().structure(0)?;
                Some((shape.get::<i32>("width").ok()? as f64, shape.get::<i32>("height").ok()? as f64))
            }
            _ => None,
        };
        if let Some([left, top, right, bottom]) = crop {
            let part = line.get("crop").downgrade();
            let pad = line.get("crop").static_pad("sink").ok_or("no pad")?;
            pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
                if let (Some((width, height)), Some(part)) = (shape(info), part.upgrade()) {
                    let even = |value: f64| value.max(0.0) as i32 / 2 * 2;
                    part.set_property("left", even(left * width));
                    part.set_property("top", even(top * height));
                    part.set_property("right", even((1.0 - right) * width));
                    part.set_property("bottom", even((1.0 - bottom) * height));
                }
                gst::PadProbeReturn::Ok
            });
        }
        if self.size.lock().unwrap().is_none() {
            // The first picture sets the size of the video. A window that changes later gets borders.
            let (me, part) = (Arc::downgrade(&self), line.get("size").downgrade());
            let pad = line.get("fit").static_pad("sink").ok_or("no pad")?;
            pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
                if let (Some((width, height)), Some(me), Some(part)) = (shape(info), me.upgrade(), part.upgrade()) {
                    {
                        let mut size = me.size.lock().unwrap();
                        if size.is_none() {
                            let share =
                                if me.tallest > 0 { (me.tallest as f64 / width.min(height)).min(1.0) } else { 1.0 };
                            let even = |value: f64| ((value * share) as u32 / 2 * 2).max(16);
                            *size = Some((even(width), even(height)));
                        }
                    }
                    if let Ok(caps) = me.caps().parse::<gst::Caps>() {
                        part.set_property("caps", caps);
                    }
                }
                gst::PadProbeReturn::Ok
            });
        }
        let me = Arc::downgrade(&self);
        line.on_sample(move |sample| {
            // A real copy. The desktop only has a few buffers. If we kept one, it would run out
            // and the picture would freeze.
            if let (Some(me), Some(copy)) = (me.upgrade(), sample.buffer_owned().and_then(|b| b.copy_deep().ok())) {
                *me.latest.lock().unwrap() = Some(copy);
                me.first.set(true);
            }
        });
        line.play()?;
        let line = Arc::new(line);
        *self.line.lock().unwrap() = Some(line.clone());
        Ok(line)
    }

    /// Open the screen again. The recording goes on with the last picture meanwhile.
    fn broke(self: Arc<Self>, text: String) {
        if self.closed.load(SeqCst) {
            return;
        }
        eprintln!("send: the screen stopped, so it is opened again. {text}");
        {
            let mut breaks = self.breaks.lock().unwrap();
            breaks.retain(|t| now() - t < 20.0);
            breaks.push(now());
            if breaks.len() > 25 {
                (self.lost)(text);
                return;
            }
        }
        thread::spawn(move || {
            let old = self.line.lock().unwrap().take();
            if let Some(old) = old {
                old.stop(Duration::from_millis(300));
            }
            let route = self.route.lock().unwrap().clone();
            // The part of the desktop that shares the screen may have to start again first.
            for _ in 0..12 {
                if self.closed.load(SeqCst) {
                    return;
                }
                let opened = match self.again() {
                    Ok(()) => self.clone().start(&route).map(drop),
                    Err(NoScreen::Failed(error)) => Err(error),
                    Err(NoScreen::Cancelled) => Err("The desktop said no.".into()),
                };
                if let Err(error) = &opened {
                    eprintln!("send: the screen did not open. {error}");
                } else {
                    if self.closed.load(SeqCst) {
                        self.close();
                    }
                    return;
                }
                thread::sleep(Duration::from_millis(500));
            }
            (self.lost)(text);
        });
    }
}
