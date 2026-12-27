//! The finished video: its picture, its length and size, and what to do with it.

use crate::app::App;
use crate::glyph::{self, Kind};
use crate::{options, place};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use gtk4_layer_shell::KeyboardMode;
use send_engine::{Frame, Saved};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::thread;

const WIDE: i32 = 384;
const STRIP: f64 = 48.0;
const HANDLE: f64 = 10.0;

pub struct Card {
    app: Rc<App>,
    window: gtk::Window,
    saved: Saved,
    picture: gtk::Picture,
    foot: gtk::Box,
    asked: Cell<u32>,
}

fn texture(frame: &Frame) -> gdk::Texture {
    gdk::MemoryTexture::new(frame.width as i32, frame.height as i32, gdk::MemoryFormat::B8g8r8x8,
                            &glib::Bytes::from(&frame.data), frame.stride).upcast()
}

/// Read a picture from the video on a worker, then use it here.
fn still(path: PathBuf, at: f64, height: u32, then: impl FnOnce(Frame) + 'static) {
    let (send, got) = async_channel::bounded(1);
    thread::spawn(move || send.send_blocking(send_engine::still(&path, at, height)));
    glib::spawn_future_local(async move {
        if let Ok(Some(frame)) = got.recv().await {
            then(frame);
        }
    });
}

impl Card {
    pub fn new(app: &Rc<App>, saved: Saved) -> Rc<Card> {
        let window = gtk::Window::builder().title("Your video").resizable(false).build();
        window.add_css_class("card-window");
        place::float(&window, "send-card", app.monitor().as_ref(), &[], KeyboardMode::OnDemand);
        let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).css_classes(["card"]).build();
        let picture = gtk::Picture::builder().width_request(WIDE).height_request(WIDE * 9 / 16)
            .content_fit(gtk::ContentFit::Cover).overflow(gtk::Overflow::Hidden).css_classes(["picture"]).build();
        let foot = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).build();
        let top = gtk::Overlay::builder().child(&picture).build();
        let close = options::small(glyph::CLOSE, "Close");
        close.add_css_class("over");
        close.set_halign(gtk::Align::End);
        close.set_valign(gtk::Align::Start);
        top.add_overlay(&close);
        card.append(&top);
        card.append(&foot);
        window.set_child(Some(&card));

        let me = Rc::new(Card { app: app.clone(), window, saved, picture, foot, asked: Cell::new(0) });
        let it = Rc::downgrade(&me);
        close.connect_clicked(move |_| if let Some(card) = it.upgrade() { card.dismiss() });
        let keys = gtk::EventControllerKey::new();
        let it = Rc::downgrade(&me);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape && let Some(card) = it.upgrade() {
                card.dismiss();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        me.window.add_controller(keys);
        me.show_at(0.0);
        me.plain();
        me.window.present();
        me
    }

    pub fn close(&self) {
        self.window.destroy();
        send_engine::release(&self.saved.take);
    }

    fn dismiss(&self) {
        self.app.card.take();
        self.close();
    }

    fn show_at(self: &Rc<Self>, at: f64) {
        let round = self.asked.get() + 1;
        self.asked.set(round);
        let me = Rc::downgrade(self);
        still(self.saved.path.clone(), at, 480, move |frame| {
            if let Some(card) = me.upgrade().filter(|c| c.asked.get() == round) {
                card.picture.set_paintable(Some(&texture(&frame)));
            }
        });
    }

    fn clear(&self) {
        while let Some(child) = self.foot.first_child() {
            self.foot.remove(&child);
        }
    }

    fn plain(self: &Rc<Self>) {
        self.clear();
        let size = self.saved.bytes as f64 / 1e6;
        let size = if size < 10.0 { format!("{size:.1} MB") } else { format!("{size:.0} MB") };
        let line = gtk::Box::builder().spacing(2).margin_start(4).build();
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(1).hexpand(true)
            .valign(gtk::Align::Center).build();
        words.append(&gtk::Label::builder().label(send_core::clock(self.saved.seconds)).xalign(0.0)
            .css_classes(["name"]).build());
        words.append(&gtk::Label::builder().label(size).xalign(0.0).css_classes(["value"]).build());
        line.append(&words);
        let act = |kind: Kind, name: &str, what: fn(&Rc<Card>)| {
            let button = options::tool(kind, name);
            let me = Rc::downgrade(self);
            button.connect_clicked(move |_| if let Some(card) = me.upgrade() { what(&card) });
            line.append(&button);
        };
        act(Kind::Line(glyph::FOLDER), "Show in folder", |c| options::show_in_folder(&c.saved.path));
        act(Kind::Line(glyph::TRIM), "Trim", |c| c.trim());
        act(Kind::Record, "Record again", |c| {
            let app = c.app.clone();
            c.dismiss();
            app.show();
        });
        let play = gtk::Button::builder().label("Play").css_classes(["main"]).margin_start(8).build();
        let me = Rc::downgrade(self);
        play.connect_clicked(move |_| if let Some(card) = me.upgrade() {
            let file = gio::File::for_path(&card.saved.path);
            let me = Rc::downgrade(&card);
            gtk::FileLauncher::new(Some(&file)).launch(gtk::Window::NONE, gio::Cancellable::NONE, move |done| {
                if done.is_err() && let Some(card) = me.upgrade() {
                    options::show_in_folder(&card.saved.path);
                }
            });
        });
        line.append(&play);
        self.foot.append(&line);
    }

    // Trim -----------------------------------------------------------------

    fn trim(self: &Rc<Self>) {
        self.clear();
        let ends = Rc::new(Cell::new((0.0, 1.0))); // parts of the length
        let pictures: Rc<RefCell<Vec<Option<gdk::Texture>>>> = Rc::new(RefCell::new(vec![None; 8]));
        let strip = gtk::DrawingArea::builder().content_width(WIDE).content_height(STRIP as i32)
            .overflow(gtk::Overflow::Hidden).css_classes(["strip"]).build();
        for n in 0..8 {
            let (pictures, strip) = (pictures.clone(), strip.clone());
            still(self.saved.path.clone(), self.saved.seconds * (n as f64 + 0.5) / 8.0, 96, move |frame| {
                pictures.borrow_mut()[n] = Some(texture(&frame));
                strip.queue_draw();
            });
        }
        let (at, seen) = (ends.clone(), pictures);
        strip.set_draw_func(move |area, pen, w, h| {
            let (w, h) = (w as f64, h as f64);
            let ink = area.color();
            pen.set_source_rgba(0.5, 0.5, 0.5, 0.25);
            let _ = pen.paint();
            for (n, picture) in seen.borrow().iter().enumerate() {
                let Some(picture) = picture else { continue };
                let mut paper = gtk::cairo::ImageSurface::create(
                    gtk::cairo::Format::Rgb24, picture.width(), picture.height()).expect("paper");
                let stride = paper.stride() as usize;
                picture.download(&mut paper.data().expect("the picture"), stride);
                let cell = w / 8.0;
                let grow = (cell / picture.width() as f64).max(h / picture.height() as f64);
                let _ = pen.save();
                pen.rectangle(cell * n as f64, 0.0, cell + 0.5, h);
                pen.clip();
                pen.translate(cell * (n as f64 + 0.5) - picture.width() as f64 * grow / 2.0, 0.0);
                pen.scale(grow, grow);
                let _ = pen.set_source_surface(&paper, 0.0, 0.0);
                let _ = pen.paint();
                let _ = pen.restore();
            }
            let (from, to) = (at.get().0 * w, at.get().1 * w);
            pen.set_source_rgba(0.07, 0.07, 0.08, 0.62);
            pen.rectangle(0.0, 0.0, from, h);
            pen.rectangle(to, 0.0, w - to, h);
            let _ = pen.fill();
            pen.set_source_rgba(ink.red() as f64, ink.green() as f64, ink.blue() as f64, 1.0);
            pen.rectangle(from, 0.0, to - from, 2.0);
            pen.rectangle(from, h - 2.0, to - from, 2.0);
            pen.rectangle(from, 0.0, HANDLE, h);
            pen.rectangle(to - HANDLE, 0.0, HANDLE, h);
            let _ = pen.fill();
        });
        let words = gtk::Label::builder().label(send_core::clock(self.saved.seconds)).xalign(0.0).hexpand(true)
            .css_classes(["name"]).margin_start(4).build();
        let drag = gtk::GestureDrag::new();
        let first: Rc<Cell<bool>> = Rc::default();
        let (at, which) = (ends.clone(), first.clone());
        drag.connect_drag_begin(move |gesture, x, _| {
            let w = gesture.widget().map_or(1.0, |w| w.width() as f64);
            which.set((x / w - at.get().0).abs() < (x / w - at.get().1).abs());
        });
        let (at, me, shown) = (ends.clone(), Rc::downgrade(self), words.clone());
        drag.connect_drag_update(move |gesture, dx, _| {
            let (Some(widget), Some(card)) = (gesture.widget(), me.upgrade()) else { return };
            let x = gesture.start_point().map_or(0.0, |p| p.0) + dx;
            let part = (x / widget.width() as f64).clamp(0.0, 1.0);
            let least = (0.5 / card.saved.seconds).min(1.0);
            let (from, to) = at.get();
            at.set(if first.get() { (part.min(to - least).max(0.0), to) } else { (from, part.max(from + least).min(1.0)) });
            let (from, to) = at.get();
            shown.set_label(&send_core::clock((to - from) * card.saved.seconds));
            card.show_at(card.saved.seconds * if first.get() { from } else { (to - 0.001).max(0.0) });
            widget.queue_draw();
        });
        strip.add_controller(drag);
        strip.set_cursor_from_name(Some("ew-resize"));

        let line = gtk::Box::builder().spacing(4).build();
        line.append(&words);
        let cancel = options::tool(Kind::Line(glyph::CLOSE), "Cancel");
        let me = Rc::downgrade(self);
        cancel.connect_clicked(move |_| if let Some(card) = me.upgrade() {
            card.plain();
            card.show_at(0.0);
        });
        line.append(&cancel);
        let save = gtk::Button::builder().label("Save").css_classes(["main"]).build();
        let me = Rc::downgrade(self);
        save.connect_clicked(move |button| if let Some(card) = me.upgrade() {
            button.set_sensitive(false);
            let (from, to) = ends.get();
            card.app.studio().trim(card.saved.take.clone(), from * card.saved.seconds, to * card.saved.seconds);
        });
        line.append(&save);
        self.foot.append(&strip);
        self.foot.append(&line);
    }
}
