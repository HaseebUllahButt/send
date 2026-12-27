//! The slim bar, and everything that opens beside it.
//!
//! It is a pop-up that hangs from a window of one pixel, just past the edge of the screen.
//! niri can keep a layer out of recordings, but it paints a black box in its place. It
//! leaves pop-ups out with no box, and the one pixel is out of sight.

use crate::app::{App, State};
use crate::glyph::{self, Glyph, Kind};
use crate::{keys, options, place, theme};
use gtk::prelude::*;
use gtk::{gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, LayerShell};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

const REST: Duration = Duration::from_secs(3);
const TIMER: i32 = 28; // the height of the timer and the space below it
const HOVER: Duration = Duration::from_millis(450);

pub struct Bar {
    app: Weak<App>,
    pub peg: gtk::Window,
    anchor: gtk::Box,
    pop: gtk::Popover,
    pill: gtk::Box,
    time: gtk::Label,
    record: Tool,
    back: Tool,
    retry: Tool,
    pause: Tool,
    shut: Tool,
    tip: gtk::Popover,
    tip_wait: RefCell<Option<glib::SourceId>>,
    side: gtk::Popover,
    side_for: Cell<&'static str>,
    count: gtk::Popover,
    number: Number,
    at: Cell<(f64, f64)>,
    left: Cell<bool>,
    rest: RefCell<Option<glib::SourceId>>,
    inside: Cell<bool>,
    drag: Cell<Option<(f64, f64)>>,
    notes: RefCell<Option<gtk::Popover>>,
    voice: RefCell<Option<Glyph>>,
}

/// A round button with a picture and a name. It is not a gtk::Button, because that one keeps
/// the press for itself, and then the bar could not be dragged from there.
#[derive(Clone)]
pub struct Tool {
    pub button: gtk::Box,
    pub glyph: Glyph,
    name: Rc<Cell<&'static str>>,
}

impl Tool {
    pub fn new(kind: Kind, name: &'static str, size: i32) -> Tool {
        let glyph = Glyph::new(kind, size);
        let button = gtk::Box::builder().css_name("button").accessible_role(gtk::AccessibleRole::Button)
            .halign(gtk::Align::Center).css_classes(["tool"]).build();
        glyph.set_hexpand(true);
        button.append(&glyph);
        let tool = Tool { button, glyph, name: Rc::new(Cell::new(name)) };
        tool.say(kind, name);
        tool
    }

    fn on_click(&self, act: impl Fn() + 'static) {
        let click = gtk::GestureClick::new();
        click.connect_pressed(|c, _, _, _| if let Some(w) = c.widget() { w.set_state_flags(gtk::StateFlags::ACTIVE, false) });
        click.connect_stopped(|c| if let Some(w) = c.widget() { w.unset_state_flags(gtk::StateFlags::ACTIVE) });
        click.connect_cancel(|c, _| if let Some(w) = c.widget() { w.unset_state_flags(gtk::StateFlags::ACTIVE) });
        click.connect_released(move |click, _, x, y| {
            let Some(widget) = click.widget() else { return };
            widget.unset_state_flags(gtk::StateFlags::ACTIVE);
            if widget.contains(x, y) {
                click.set_state(gtk::EventSequenceState::Claimed);
                act();
            }
        });
        self.button.add_controller(click);
    }

    fn say(&self, kind: Kind, name: &'static str) {
        self.glyph.set_kind(kind);
        self.name.set(name);
        self.button.update_property(&[gtk::accessible::Property::Label(name)]);
    }
}

fn popover(parent: &impl IsA<gtk::Widget>) -> gtk::Popover {
    let made = gtk::Popover::builder().has_arrow(false).autohide(false).build();
    made.set_parent(parent);
    made
}

impl Bar {
    pub fn new(app: &Rc<App>) -> Rc<Bar> {
        let peg = gtk::Window::builder().title("Send side bar").default_width(1).default_height(1).build();
        peg.add_css_class("peg");
        let settings = app.settings.borrow();
        place::float(&peg, "send-private", app.monitor().as_ref(), &[Edge::Top, Edge::Left], KeyboardMode::None);
        let anchor = gtk::Box::builder().width_request(1).height_request(1).build();
        peg.set_child(Some(&anchor));

        let pill = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
        pill.add_css_class("pill");
        let time = gtk::Label::builder().label("0:00").css_classes(["time"]).visible(false).build();
        let record = Tool::new(Kind::Record, "Record", 20);
        let back = Tool::new(Kind::Rewind(settings.rewind_seconds as u32), "Rewind", 20);
        let retry = Tool::new(Kind::Line(glyph::RETRY), "Retry", 20);
        let pause = Tool::new(Kind::Line(glyph::PAUSE), "Pause", 20);
        let gear = Tool::new(Kind::Line(glyph::SETTINGS), "Settings", 16);
        let shut = Tool::new(Kind::Line(glyph::CLOSE), "Close", 16);
        gear.button.add_css_class("quiet");
        gear.button.add_css_class("apart");
        shut.button.add_css_class("quiet");
        drop(settings);

        let pop = popover(&anchor);
        pop.set_child(Some(&pill));
        let count = popover(&anchor);
        count.set_can_target(false);
        let number = Number::new();
        count.set_child(Some(&number.area));
        let tip = popover(&pill);
        tip.set_can_target(false);
        let side = popover(&pill);

        let bar = Rc::new(Bar {
            app: Rc::downgrade(app), peg, anchor, pop, pill, time,
            record: record.clone(), back: back.clone(), retry: retry.clone(), pause: pause.clone(), shut: shut.clone(),
            tip, tip_wait: RefCell::default(), side, side_for: Cell::new(""), count, number,
            at: Cell::default(), left: Cell::new(false), rest: RefCell::default(), inside: Cell::new(false),
            drag: Cell::new(None), notes: RefCell::default(), voice: RefCell::default(),
        });
        bar.pill.append(&bar.time);
        for tool in [&record, &back, &retry, &pause, &gear, &shut] {
            bar.pill.append(&tool.button);
        }
        let on = |tool: &Tool, key: &'static str, act: fn(&Rc<App>)| {
            let me = Rc::downgrade(&bar);
            tool.on_click(move || {
                let Some(bar) = me.upgrade() else { return };
                bar.hide_tip();
                if let Some(app) = bar.app.upgrade() {
                    act(&app);
                }
            });
            bar.hint(tool, key);
        };
        on(&record, "go", |app| if app.state.get() == State::Ready { app.record() } else { app.stop() });
        on(&back, "rewind", |app| app.rewind(None));
        on(&retry, "retry", |app| app.retry());
        on(&pause, "toggle", |app| app.toggle());
        on(&shut, "", |app| app.close());
        let me = Rc::downgrade(&bar);
        let beside = gear.button.clone();
        gear.on_click(move || if let Some(bar) = me.upgrade() { bar.settings(&beside) });
        bar.hint(&gear, "");
        bar.hands();
        bar.settle();
        bar.show_state(State::Ready);
        bar
    }

    pub fn show(&self) {
        // The peg stays for the whole session. It cannot be seen, and the next time is quicker.
        self.peg.present();
        if place::layers() {
            self.pop.popup();
        } else {
            // X11 has to move the peg first. The pop-up follows from there.
            let (pop, peg) = (self.pop.clone(), self.peg.clone());
            glib::timeout_add_local_once(Duration::from_millis(30), move || if peg.is_mapped() { pop.popup() });
        }
        self.wake();
    }

    pub fn hide(&self) {
        if self.notes.borrow().is_some() {
            self.notes();
        }
        self.close_side();
        self.hide_tip();
        self.count(0, 1.0);
        self.pop.popdown();
    }

    pub fn close_for_good(&self) {
        self.hide();
        for pop in [&self.tip, &self.side, &self.count, &self.pop] {
            pop.unparent();
        }
        self.peg.destroy();
    }

    /// Call this once, after the first picture of the bar left for the screen.
    pub fn when_drawn(&self, then: impl FnOnce() + 'static) {
        let then = RefCell::new(Some(then));
        let frames = Cell::new(0);
        self.pill.add_tick_callback(move |_, _| {
            frames.set(frames.get() + 1);
            if frames.get() < 2 {
                return glib::ControlFlow::Continue;
            }
            if let Some(then) = then.take() {
                glib::idle_add_local_once(then);
            }
            glib::ControlFlow::Break
        });
    }

    // Where it is ----------------------------------------------------------

    fn room(&self) -> gdk::Rectangle {
        self.app.upgrade().and_then(|a| a.monitor()).map(|m| m.geometry()).unwrap_or(gdk::Rectangle::new(0, 0, 1280, 720))
    }

    /// Hang it from the left or right edge, at the height where it was left.
    fn settle(&self) {
        let Some(app) = self.app.upgrade() else { return };
        let (room, bar) = (self.room(), app.settings.borrow().bar.clone());
        self.left.set(bar.side == "left");
        self.move_to(self.edge(), room.height() as f64 * bar.height);
        let way = if self.left.get() { gtk::PositionType::Right } else { gtk::PositionType::Left };
        self.pop.set_position(way);
        self.side.set_position(way);
        self.tip.set_position(way);
        let lift = if self.time.is_visible() { -TIMER / 2 } else { 0 };
        self.pop.set_offset(if self.left.get() { 1 } else { -1 }, lift);
        self.side.set_offset(if self.left.get() { 4 } else { -4 }, 0);
    }

    fn edge(&self) -> f64 {
        if self.left.get() { -1.0 } else { self.room().width() as f64 }
    }

    fn move_to(&self, x: f64, y: f64) {
        self.at.set((x, y));
        place::move_to(&self.peg, x.round() as i32, y.round() as i32);
    }

    /// Drag any part of it. The bar moves under the pointer, so each step adds what is still missing.
    fn hands(self: &Rc<Self>) {
        let drag = gtk::GestureDrag::builder().build();
        let me = Rc::downgrade(self);
        drag.connect_drag_update(move |gesture, dx, dy| {
            eprintln!("drag {dx} {dy}");
            let Some(bar) = me.upgrade() else { return };
            if bar.drag.get().is_none() {
                if dx.hypot(dy) < 8.0 {
                    return;
                }
                bar.drag.set(Some((dx, dy)));
                gesture.set_state(gtk::EventSequenceState::Claimed);
                bar.close_side();
                bar.hide_tip();
                bar.pill.set_cursor_from_name(Some("grabbing"));
            }
            let (x, y) = bar.at.get();
            let start = bar.drag.get().unwrap_or_default();
            bar.move_to(x + dx - start.0, y + dy - start.1);
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_end(move |_, _, _| if let Some(bar) = me.upgrade() { bar.let_go() });
        self.pill.add_controller(drag);

        let hover = gtk::EventControllerMotion::new();
        let me = Rc::downgrade(self);
        hover.connect_enter(move |_, _, _| if let Some(bar) = me.upgrade() {
            bar.inside.set(true);
            bar.wake();
        });
        let me = Rc::downgrade(self);
        hover.connect_leave(move |_| if let Some(bar) = me.upgrade() {
            bar.inside.set(false);
            bar.wake();
        });
        self.pill.add_controller(hover);
    }

    fn let_go(self: &Rc<Self>) {
        if self.drag.take().is_none() {
            return;
        }
        self.pill.set_cursor_from_name(None);
        let (room, (x, y)) = (self.room(), self.at.get());
        let half = self.pill.width() as f64 / 2.0;
        let middle = if self.left.get() { x + half } else { x - half };
        let to_left = middle < room.width() as f64 / 2.0;
        // The other side hangs from the other edge of the pill, so start from the same picture.
        let from = if to_left == self.left.get() { x } else if to_left { x - half * 2.0 } else { x + half * 2.0 };
        let half_high = self.pill.height() as f64 / 2.0 + 8.0;
        let high = room.height() as f64;
        let end_y = y.clamp(half_high.min(high / 2.0), (high - half_high).max(high / 2.0));
        if let Some(app) = self.app.upgrade() {
            app.change(|s| {
                s.bar.side = if to_left { "left" } else { "right" }.into();
                s.bar.height = end_y / high;
            });
        }
        let turned = to_left != self.left.get();
        self.settle();
        if turned {
            self.pop.popdown();
            self.pop.popup();
        }
        if theme::moves() {
            self.glide((from, y), (self.edge(), end_y));
        }
    }

    fn glide(self: &Rc<Self>, from: (f64, f64), to: (f64, f64)) {
        self.move_to(from.0, from.1);
        let (me, start) = (Rc::downgrade(self), Cell::new(0));
        self.anchor.add_tick_callback(move |_, clock| {
            let Some(bar) = me.upgrade().filter(|b| b.drag.get().is_none()) else { return glib::ControlFlow::Break };
            if start.get() == 0 {
                start.set(clock.frame_time());
            }
            let part = ((clock.frame_time() - start.get()) as f64 / 200_000.0).min(1.0);
            let eased = 1.0 - (1.0 - part).powi(3);
            bar.move_to(from.0 + (to.0 - from.0) * eased, from.1 + (to.1 - from.1) * eased);
            bar.anchor.queue_draw();
            if part < 1.0 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }

    /// Full strength now. While it records, fade after a while without the pointer.
    fn wake(self: &Bar) {
        self.pill.remove_css_class("faded");
        if let Some(old) = self.rest.take() {
            old.remove();
        }
        let app = self.app.upgrade();
        if self.inside.get() || self.side.is_visible() || app.is_none_or(|a| a.state.get() != State::Recording) {
            return;
        }
        let me = self.app.clone();
        self.rest.replace(Some(glib::timeout_add_local_once(REST, move || {
            if let Some(bar) = me.upgrade().and_then(|a| a.bar.borrow().clone()) {
                bar.rest.take();
                bar.pill.add_css_class("faded");
            }
        })));
    }

    // Names ----------------------------------------------------------------

    fn hint(self: &Rc<Self>, tool: &Tool, key: &'static str) {
        let hover = gtk::EventControllerMotion::new();
        let (me, tool_) = (Rc::downgrade(self), tool.clone());
        hover.connect_enter(move |_, _, _| {
            let Some(bar) = me.upgrade().filter(|b| b.drag.get().is_none()) else { return };
            let (me, tool) = (me.clone(), tool_.clone());
            let wait = if bar.tip.is_visible() { Duration::from_millis(1) } else { HOVER };
            let source = glib::timeout_add_local_once(wait, move || {
                if let Some(bar) = me.upgrade() {
                    bar.tip_wait.take();
                    bar.show_tip(&tool, key);
                }
            });
            if let Some(old) = bar.tip_wait.replace(Some(source)) {
                old.remove();
            }
        });
        let me = Rc::downgrade(self);
        hover.connect_leave(move |_| if let Some(bar) = me.upgrade() { bar.hide_tip() });
        tool.button.add_controller(hover);
    }

    fn show_tip(&self, tool: &Tool, key: &'static str) {
        if self.side.is_visible() {
            return;
        }
        let line = gtk::Box::builder().spacing(10).css_classes(["tip"]).build();
        line.append(&gtk::Label::new(Some(tool.name.get())));
        if let Some(keys) = keys::shortcut(key).filter(|_| !key.is_empty()) {
            line.append(&gtk::Label::builder().label(keys).css_classes(["cap"]).build());
        }
        self.tip.popdown();
        self.tip.set_child(Some(&line));
        self.point(&self.tip, &tool.button);
        self.tip.popup();
    }

    fn hide_tip(&self) {
        if let Some(wait) = self.tip_wait.take() {
            wait.remove();
        }
        self.tip.popdown();
    }

    fn point(&self, pop: &gtk::Popover, at: &impl IsA<gtk::Widget>) {
        if let Some(bounds) = at.compute_bounds(&self.pill) {
            pop.set_pointing_to(Some(&gdk::Rectangle::new(
                0, bounds.y() as i32, self.pill.width(), bounds.height() as i32)));
        }
    }

    // What opens beside it -------------------------------------------------

    /// Show this beside a button. The same button closes it again.
    fn open_side(&self, what: &'static str, at: &impl IsA<gtk::Widget>, child: &impl IsA<gtk::Widget>) {
        self.hide_tip();
        self.side.popdown();
        self.side.set_child(Some(child));
        self.point(&self.side, at);
        self.side.popup();
        self.side_for.set(what);
        self.wake();
    }

    pub fn close_side(&self) {
        if self.side.is_visible() {
            self.side.popdown();
            self.side_for.set("");
            self.typing(false);
            self.wake();
        }
    }

    /// A pop-up at a place on the screen that no video shows.
    pub fn private_popover(&self, x: f64, y: f64, above: bool) -> gtk::Popover {
        let pop = popover(&self.anchor);
        let (px, py) = self.at.get();
        pop.set_position(if above { gtk::PositionType::Top } else { gtk::PositionType::Bottom });
        pop.set_offset((x - px) as i32, (y - py) as i32);
        pop
    }

    /// The owner's notes, at the top middle, close to the camera. No video shows them.
    pub fn notes(&self) {
        if let Some(open) = self.notes.take() {
            open.popdown();
            return open.unparent();
        }
        let Some(app) = self.app.upgrade() else { return };
        let words = gtk::Label::builder().label(&app.settings.borrow().notes).wrap(true).xalign(0.0)
            .width_chars(44).max_width_chars(44).css_classes(["panel", "notes"]).build();
        let pop = self.private_popover(self.room().width() as f64 / 2.0, 8.0, false);
        pop.set_child(Some(&words));
        pop.popup();
        self.notes.replace(Some(pop));
    }

    /// Typing is only possible while something wants it. Else the keys stay with the owner's apps.
    pub fn typing(&self, on: bool) {
        if place::layers() {
            self.peg.set_keyboard_mode(if on { KeyboardMode::OnDemand } else { KeyboardMode::None });
        }
    }

    fn is_open(&self, what: &str) -> bool {
        self.side.is_visible() && self.side_for.get() == what
    }

    fn settings(&self, at: &gtk::Box) {
        if self.is_open("settings") {
            return self.close_side();
        }
        if let Some(app) = self.app.upgrade() {
            self.open_side("settings", at, &options::settings(&app));
        }
    }

    /// Something the owner must know, with a button to close it.
    pub fn tell(&self, words: &str) {
        let line = gtk::Box::builder().spacing(6).css_classes(["panel"]).build();
        line.append(&gtk::Label::builder().label(words).wrap(true).xalign(0.0).max_width_chars(34)
            .css_classes(["words"]).build());
        let close = options::small(glyph::CLOSE, "Close");
        close.set_valign(gtk::Align::Start);
        let me = self.app.clone();
        close.connect_clicked(move |_| if let Some(bar) = me.upgrade().and_then(|a| a.bar.borrow().clone()) {
            bar.close_side();
        });
        line.append(&close);
        self.open_side("words", &self.pill, &line);
    }

    // What it shows --------------------------------------------------------

    pub fn show_state(&self, state: State) {
        let going = matches!(state, State::Recording | State::Paused);
        if state == State::Ready {
            self.record.say(Kind::Record, "Record");
        } else {
            self.record.say(Kind::Stop, "Stop");
        }
        if state == State::Paused {
            self.pause.say(Kind::Line(glyph::PLAY), "Continue");
        } else {
            self.pause.say(Kind::Line(glyph::PAUSE), "Pause");
        }
        // During a countdown, another press goes further back.
        let back = going || (state == State::Starting && self.app.upgrade().is_some_and(|a| a.has_take()));
        self.record.button.set_sensitive(state != State::Saving);
        self.back.button.set_sensitive(back);
        self.retry.button.set_sensitive(back);
        self.pause.button.set_sensitive(going);
        self.shut.button.set_sensitive(state == State::Ready);
        self.show_choices();
        // The timer comes on top. Lift the bar by half of it, so the buttons stay where they are.
        self.time.set_visible(state != State::Ready);
        self.pop.set_offset(if self.left.get() { 1 } else { -1 }, if state == State::Ready { 0 } else { -TIMER / 2 });
        self.close_side();
        self.wake();
    }

    pub fn show_choices(&self) {
        if let Some(app) = self.app.upgrade() {
            self.back.say(Kind::Rewind(app.settings.borrow().rewind_seconds as u32), "Rewind");
        }
    }

    /// The ring in the open settings follows the voice.
    pub fn level(&self, level: f32) {
        if let Some(glyph) = &*self.voice.borrow() {
            glyph.set_level(level);
        }
    }

    pub fn show_voice(&self, glyph: Option<Glyph>) {
        self.voice.replace(glyph);
    }

    pub fn show_time(&self, seconds: f64, planned: f64) {
        let words = send_core::clock(seconds);
        if self.time.label() != words {
            self.time.set_label(&words);
            let left = planned - seconds;
            for (name, on) in [("near", left > 0.0 && left <= 30.0), ("over", left <= 0.0)] {
                if planned > 0.0 && on { self.time.add_css_class(name) } else { self.time.remove_css_class(name) }
            }
        }
    }

    /// The big number in the middle of the screen. 0 takes it away. It is a pop-up, so no video shows it.
    pub fn count(&self, number: u32, seconds: f64) {
        if number == 0 {
            return self.count.popdown();
        }
        self.number.start(number, seconds);
        if !self.count.is_visible() {
            let (room, (x, y)) = (self.room(), self.at.get());
            let size = Number::SIZE;
            self.count.set_position(gtk::PositionType::Bottom);
            self.count.set_offset((room.width() as f64 / 2.0 - x) as i32,
                                  (room.height() as f64 / 2.0 - y) as i32 - size / 2);
            self.count.popup();
        }
    }
}

/// 3, 2, 1, with a ring that runs out.
#[derive(Clone)]
struct Number {
    area: gtk::DrawingArea,
    now: Rc<Cell<(u32, i64, f64)>>,
}

impl Number {
    const SIZE: i32 = 200;

    fn new() -> Number {
        let now: Rc<Cell<(u32, i64, f64)>> = Rc::default();
        let area = gtk::DrawingArea::builder().content_width(Self::SIZE).content_height(Self::SIZE).build();
        let seen = now.clone();
        area.set_draw_func(move |area, pen, w, h| {
            let (number, start, seconds) = seen.get();
            let part = ((glib::monotonic_time() - start) as f64 / 1e6 / seconds).clamp(0.0, 1.0);
            let (x, y) = (w as f64 / 2.0, h as f64 / 2.0);
            pen.set_source_rgba(0.09, 0.09, 0.105, 0.82);
            pen.arc(x, y, 92.0, 0.0, std::f64::consts::TAU);
            let _ = pen.fill();
            pen.set_line_width(3.0);
            pen.set_line_cap(gtk::cairo::LineCap::Round);
            pen.set_source_rgba(1.0, 1.0, 1.0, 0.16);
            pen.arc(x, y, 82.0, 0.0, std::f64::consts::TAU);
            let _ = pen.stroke();
            if theme::moves() {
                pen.set_source_rgba(1.0, 1.0, 1.0, 0.95);
                let top = -std::f64::consts::FRAC_PI_2;
                pen.arc(x, y, 82.0, top, top + std::f64::consts::TAU * (1.0 - part));
                let _ = pen.stroke();
            }
            let words = area.create_pango_layout(Some(&number.to_string()));
            let mut font = area.pango_context().font_description().unwrap_or_default();
            font.set_weight(gtk::pango::Weight::Medium);
            font.set_absolute_size(88.0 * gtk::pango::SCALE as f64);
            words.set_font_description(Some(&font));
            let (ink, _) = words.pixel_extents();
            pen.move_to(x - ink.x() as f64 - ink.width() as f64 / 2.0, y - ink.y() as f64 - ink.height() as f64 / 2.0);
            pen.set_source_rgb(1.0, 1.0, 1.0);
            pangocairo::functions::show_layout(pen, &words);
        });
        area.add_tick_callback(|area, _| {
            area.queue_draw();
            glib::ControlFlow::Continue
        });
        Number { area, now }
    }

    fn start(&self, number: u32, seconds: f64) {
        self.now.set((number, glib::monotonic_time(), seconds));
        self.area.queue_draw();
    }
}

