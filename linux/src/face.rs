//! Your face on the screen. One clear sheet covers the screen and never moves, so a drag is smooth.
//! Only the face takes the pointer. Everything else goes to the apps below.

use crate::app::App;
use crate::glyph::{self, Kind};
use crate::{options, place, theme};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{cairo, gdk, glib, graphene, gsk};
use gtk4_layer_shell::{Edge, KeyboardMode};
use send_core::settings::{Face, Settings};
use send_engine::{DrawnFace, Frame};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

const MARGIN: f64 = 28.0;
const SNAP: f64 = 60.0;
const SMALLEST: f64 = 100.0;
const LARGEST: f64 = 560.0;
const GRIP: f64 = 12.0;
pub const CORNERS: [(&str, f64, f64); 4] =
    [("top-left", 0.0, 0.0), ("top-right", 1.0, 0.0), ("bottom-left", 0.0, 1.0), ("bottom-right", 1.0, 1.0)];

/// The part of the screen the face may use: the recorded area, or all of it.
pub fn room(settings: &Settings) -> [f64; 4] {
    settings.area.filter(|_| settings.record == "area").unwrap_or([0.0, 0.0, 1.0, 1.0])
}

pub fn radius(shape: &str, size: f64) -> f64 {
    match shape { "circle" => size / 2.0, "rounded" => size * 0.18, _ => 0.0 }
}

/// The room the face may use: left, top, and what is free beside it.
fn limits(area: [f64; 4], size: f64, w: f64, h: f64) -> (f64, f64, f64, f64) {
    let [left, top, right, bottom] = area;
    (left * w, top * h, ((right - left) * w - size).max(1.0), ((bottom - top) * h - size).max(1.0))
}

/// Top left of the face in a screen of this size.
pub fn spot(face: &Face, area: [f64; 4], w: f64, h: f64, scale: f64) -> (f64, f64) {
    let (left, top, free_x, free_y) = limits(area, face.size * scale, w, h);
    let edge = |end: f64, free: f64| if end == 0.0 { MARGIN * scale } else { (free - MARGIN * scale).max(0.0) };
    match CORNERS.iter().find(|c| Some(c.0) == face.corner.as_deref()) {
        Some((_, x, y)) => (left + edge(*x, free_x), top + edge(*y, free_y)),
        None => (left + face.x * free_x, top + face.y * free_y),
    }
}

fn put(face: &mut Face, area: [f64; 4], x: f64, y: f64, w: f64, h: f64, snap: bool) {
    let (left, top, free_x, free_y) = limits(area, face.size, w, h);
    let (x, y) = ((x - left).clamp(0.0, free_x), (y - top).clamp(0.0, free_y));
    let near = |at: f64, end: f64, free: f64| (at - if end == 0.0 { MARGIN } else { free - MARGIN }).abs() < SNAP;
    face.corner = CORNERS.iter().find(|c| snap && near(x, c.1, free_x) && near(y, c.2, free_y)).map(|c| c.0.into());
    (face.x, face.y) = (x / free_x, y / free_y);
}

/// The face for a recording of one window, where the one on the screen is not in the picture.
pub fn drawn(face: &Face, size: (u32, u32), scale: f64) -> DrawnFace {
    let (w, h) = (size.0 as f64, size.1 as f64);
    let scale = scale * (h / 700.0).min(1.0);
    let side = (face.size * scale).min(w.min(h));
    let (x, y) = spot(face, [0.0, 0.0, 1.0, 1.0], w, h, scale);
    DrawnFace { x: x as i32, y: y as i32, size: side as u32 / 2 * 2, radius: radius(&face.shape, side), mirror: face.mirror }
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Hand {
    #[default]
    Away,
    Over,
    Move,
    Size,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Sheet {
        pub app: RefCell<Weak<App>>,
        pub picture: RefCell<Option<gdk::MemoryTexture>>,
        pub shadow: RefCell<Option<(gdk::MemoryTexture, String, i32)>>,
        pub shown: Cell<Option<(f64, f64)>>, // where it is drawn now, while it glides to its place
        pub clear: Cell<f64>, // 0 to 1 while it fades in
        pub hand: Cell<Hand>,
        pub held: Cell<(f64, f64, f64)>,
        pub glides: Cell<bool>,
        pub region: Cell<Option<(i32, i32, i32)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Sheet {
        const NAME: &'static str = "SendFace";
        type Type = super::Sheet;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Sheet {}

    impl WidgetImpl for Sheet {
        fn size_allocate(&self, w: i32, h: i32, base: i32) {
            self.parent_size_allocate(w, h, base);
            if !self.obj().busy() {
                self.shown.set(None);
            }
            self.region.set(None);
            let it = self.obj().clone();
            glib::idle_add_local_once(move || it.touch());
        }

        fn snapshot(&self, pen: &gtk::Snapshot) {
            let it = self.obj();
            let Some(app) = self.app.borrow().upgrade() else { return };
            let settings = app.settings.borrow();
            let (w, h) = (it.width() as f64, it.height() as f64);
            if settings.record == "area" && let Some([l, t, r, b]) = settings.area {
                // Just outside the area, so it is not in the video.
                let box_ = graphene::Rect::new((l * w) as f32 - 3.0, (t * h) as f32 - 3.0,
                                               ((r - l) * w) as f32 + 6.0, ((b - t) * h) as f32 + 6.0);
                let red = gdk::RGBA::parse(glyph::RED).unwrap();
                pen.append_border(&gsk::RoundedRect::from_rect(box_, 4.0), &[2.0; 4], &[red; 4]);
            }
            let picture = self.picture.borrow();
            let Some(picture) = picture.as_ref().filter(|_| settings.face.visible) else { return };
            let face = &settings.face;
            let (x, y) = self.shown.get().unwrap_or_else(|| {
                let at = it.goal(&app);
                self.shown.set(Some(at));
                at
            });
            let size = face.size as f32;
            let corner = radius(&face.shape, face.size) as f32;
            pen.push_opacity(self.clear.get());
            pen.save();
            pen.translate(&graphene::Point::new(x as f32, y as f32));
            let mut shadow = self.shadow.borrow_mut();
            if shadow.as_ref().is_none_or(|s| s.1 != face.shape || s.2 != face.size as i32) {
                *shadow = Some((shade(face.size, corner as f64), face.shape.clone(), face.size as i32));
            }
            let room = SHADE as f32;
            pen.append_texture(&shadow.as_ref().unwrap().0,
                               &graphene::Rect::new(-room, -room, size + room * 2.0, size + room * 2.0));
            let whole = graphene::Rect::new(0.0, 0.0, size, size);
            let shape = gsk::RoundedRect::from_rect(whole, corner);
            pen.push_rounded_clip(&shape);
            pen.save();
            if face.mirror {
                pen.translate(&graphene::Point::new(size, 0.0));
                pen.scale(-1.0, 1.0);
            }
            pen.append_scaled_texture(picture, gsk::ScalingFilter::Linear, &whole);
            pen.restore();
            pen.pop();
            pen.append_border(&shape, &[1.5; 4], &[gdk::RGBA::new(1.0, 1.0, 1.0, 0.9); 4]);
            pen.restore();
            pen.pop();
        }
    }
}

const SHADE: i32 = 24;

/// A soft shadow, painted once for each size and shape. A live one would cost work in every picture.
fn shade(size: f64, corner: f64) -> gdk::MemoryTexture {
    let side = size as i32 + SHADE * 2;
    let mut paper = cairo::ImageSurface::create(cairo::Format::ARgb32, side, side).expect("paper");
    let pen = cairo::Context::new(&paper).expect("a pen");
    let steps = 14;
    for step in 0..steps {
        let grow = (SHADE - 5) as f64 * (1.0 - step as f64 / steps as f64);
        let (from, wide, turn) = (SHADE as f64 - grow, size + grow * 2.0, std::f64::consts::FRAC_PI_2);
        let corner = (corner + grow).min(wide / 2.0);
        pen.new_path();
        for (n, (cx, cy)) in [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)].into_iter().enumerate() {
            let (x, y) = (from + corner + cx * (wide - corner * 2.0), from + 4.0 + corner + cy * (wide - corner * 2.0));
            pen.arc(x, y, corner, (n as f64 - 1.0) * turn, n as f64 * turn);
        }
        pen.set_source_rgba(0.0, 0.0, 0.0, 0.004 + 0.0022 * step as f64);
        let _ = pen.fill();
    }
    drop(pen);
    let stride = paper.stride() as usize;
    let bytes = glib::Bytes::from(&*paper.data().expect("the picture"));
    gdk::MemoryTexture::new(side, side, gdk::MemoryFormat::B8g8r8a8Premultiplied, &bytes, stride)
}

glib::wrapper! {
    pub struct Sheet(ObjectSubclass<imp::Sheet>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Sheet {
    fn app(&self) -> Option<Rc<App>> {
        self.imp().app.borrow().upgrade()
    }

    fn busy(&self) -> bool {
        matches!(self.imp().hand.get(), Hand::Move | Hand::Size)
    }

    fn goal(&self, app: &App) -> (f64, f64) {
        let settings = app.settings.borrow();
        spot(&settings.face, room(&settings), self.width() as f64, self.height() as f64, 1.0)
    }

    /// Something about the face changed. Go to its place, with a short movement when it is not in the hand.
    fn changed(&self) {
        let (imp, Some(app)) = (self.imp(), self.app()) else { return };
        if self.busy() || imp.shown.get().is_none() || !theme::moves() {
            imp.shown.set(Some(self.goal(&app)));
        } else if !imp.glides.replace(true) {
            self.add_tick_callback(|sheet, _| {
                let (imp, Some(app)) = (sheet.imp(), sheet.app()) else { return glib::ControlFlow::Break };
                let ((gx, gy), (x, y)) = (sheet.goal(&app), imp.shown.get().unwrap_or_default());
                let done = sheet.busy() || (gx - x).abs() + (gy - y).abs() < 0.7;
                if !sheet.busy() {
                    imp.shown.set(Some(if done { (gx, gy) } else { (x + (gx - x) * 0.3, y + (gy - y) * 0.3) }));
                }
                sheet.queue_draw();
                imp.glides.set(!done);
                if done { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
            });
        }
        self.queue_draw();
        self.touch();
    }

    fn touch(&self) {
        let (Some(app), Some(window)) = (self.app(), self.native()) else { return };
        let face = app.settings.borrow().face.clone();
        // While it is in the hand, take the pointer everywhere. Without a compositor, keep to the shape.
        let whole = self.busy() && self.display().is_composited();
        let area = if whole {
            Some((0, 0, i32::MAX))
        } else if face.visible && self.imp().picture.borrow().is_some() && self.width() > 0 {
            let (x, y) = self.goal(&app);
            Some((x as i32, y as i32, face.size as i32))
        } else {
            None
        };
        if window.surface().is_some() && (self.imp().region.replace(area) != area || area.is_none()) {
            place::touch(&window, area.map(|(x, y, side)| {
                let side = if side == i32::MAX { self.width().max(self.height()) } else { side };
                cairo::RectangleInt::new(x, y, side, side)
            }), radius(&face.shape, face.size));
        }
    }

    fn holds(&self, app: &App, x: f64, y: f64) -> bool {
        let ((left, top), face) = (self.goal(app), &app.settings.borrow().face);
        let inside = |at: f64| (0.0..=face.size).contains(&at);
        face.visible && self.imp().picture.borrow().is_some() && inside(x - left) && inside(y - top)
    }

    fn near_edge(&self, app: &App, x: f64, y: f64) -> bool {
        let (left, top) = self.goal(app);
        let face = &app.settings.borrow().face;
        let (half, dx, dy) = (face.size / 2.0, x - left - face.size / 2.0, y - top - face.size / 2.0);
        if face.shape == "circle" { dx.hypot(dy) > half - GRIP } else { dx.abs().max(dy.abs()) > half - GRIP }
    }
}

pub struct Stage {
    app: Weak<App>,
    window: gtk::Window,
    pub sheet: Sheet,
    controls: RefCell<Option<gtk::Popover>>,
    leaving: RefCell<Option<glib::SourceId>>,
}

impl Stage {
    pub fn new(app: &Rc<App>) -> Rc<Stage> {
        let window = gtk::Window::builder().title("Send face").build();
        window.add_css_class("clear");
        let sheet: Sheet = glib::Object::builder().property("hexpand", true).property("vexpand", true).build();
        sheet.imp().app.replace(Rc::downgrade(app));
        window.set_child(Some(&sheet));
        let monitor = app.monitor();
        place::float(&window, "send-face", monitor.as_ref(), &[Edge::Left, Edge::Right, Edge::Top, Edge::Bottom],
                     KeyboardMode::None);
        let stage = Rc::new(Stage {
            app: Rc::downgrade(app), window, sheet, controls: RefCell::default(), leaving: RefCell::default(),
        });
        stage.hands();
        stage.window.present();
        stage
    }

    pub fn close(&self) {
        self.hide_controls();
        self.window.destroy();
    }

    pub fn picture(&self, frame: Option<&Frame>) {
        let imp = self.sheet.imp();
        let texture = frame.map(|f| {
            gdk::MemoryTexture::new(f.width as i32, f.height as i32, gdk::MemoryFormat::B8g8r8x8,
                                    &glib::Bytes::from(&f.data), f.stride)
        });
        let first = imp.picture.replace(texture).is_none() && frame.is_some();
        if first {
            imp.clear.set(if theme::moves() { 0.0 } else { 1.0 });
            let start = Cell::new(0);
            self.sheet.add_tick_callback(move |sheet, clock| {
                if start.get() == 0 {
                    start.set(clock.frame_time());
                }
                let part = ((clock.frame_time() - start.get()) as f64 / 220_000.0).min(1.0);
                sheet.imp().clear.set(part);
                sheet.queue_draw();
                if part < 1.0 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
            });
        }
        if first || frame.is_none() {
            self.sheet.touch();
        }
        self.sheet.queue_draw();
    }

    pub fn changed(&self) {
        self.sheet.changed();
    }

    // Hands ----------------------------------------------------------------

    fn hands(self: &Rc<Self>) {
        let drag = gtk::GestureDrag::new();
        let me = Rc::downgrade(self);
        drag.connect_drag_begin(move |_, x, y| {
            let Some((stage, app)) = me.upgrade().and_then(|s| Some((s.clone(), s.app.upgrade()?))) else { return };
            let imp = stage.sheet.imp();
            let (left, top) = imp.shown.get().unwrap_or_else(|| stage.sheet.goal(&app));
            imp.held.set((left, top, app.settings.borrow().face.size));
            imp.hand.set(if stage.sheet.near_edge(&app, x, y) { Hand::Size } else { Hand::Move });
            stage.sheet.set_cursor_from_name(Some(if imp.hand.get() == Hand::Size { "nwse-resize" } else { "grabbing" }));
            stage.sheet.touch();
            stage.hide_controls();
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_update(move |gesture, dx, dy| if let Some(stage) = me.upgrade() {
            stage.dragged(gesture.start_point().unwrap_or_default(), dx, dy, false);
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_end(move |gesture, dx, dy| if let Some(stage) = me.upgrade() {
            let moved = dx.hypot(dy) > 2.0;
            let was = stage.sheet.imp().hand.get();
            if moved {
                stage.dragged(gesture.start_point().unwrap_or_default(), dx, dy, false);
            }
            stage.sheet.imp().hand.set(Hand::Over);
            if moved && was == Hand::Move {
                stage.dragged((0.0, 0.0), dx, dy, true);
            }
            stage.sheet.set_cursor_from_name(Some("grab"));
            stage.sheet.changed();
        });
        self.sheet.add_controller(drag);

        let hover = gtk::EventControllerMotion::new();
        let me = Rc::downgrade(self);
        hover.connect_motion(move |_, x, y| {
            let Some((stage, app)) = me.upgrade().and_then(|s| Some((s.clone(), s.app.upgrade()?))) else { return };
            if !stage.sheet.busy() && stage.sheet.holds(&app, x, y) {
                let edge = stage.sheet.near_edge(&app, x, y);
                stage.sheet.set_cursor_from_name(Some(if edge { "nwse-resize" } else { "grab" }));
                stage.stay();
                if stage.controls.borrow().is_none() {
                    stage.show_controls(&app);
                }
            }
        });
        let me = Rc::downgrade(self);
        hover.connect_leave(move |_| if let Some(stage) = me.upgrade() { stage.leave() });
        self.sheet.add_controller(hover);
    }

    fn dragged(&self, start: (f64, f64), dx: f64, dy: f64, snap: bool) {
        let Some(app) = self.app.upgrade() else { return };
        let (w, h) = (self.sheet.width() as f64, self.sheet.height() as f64);
        let (left, top, size) = self.sheet.imp().held.get();
        let sizing = self.sheet.imp().hand.get() == Hand::Size;
        app.change_face(|face, room| {
            if sizing {
                // The middle stays where it is.
                let (cx, cy) = (left + size / 2.0, top + size / 2.0);
                let (before, now) = ((start.0 - cx).hypot(start.1 - cy), (start.0 + dx - cx).hypot(start.1 + dy - cy));
                face.size = (size * now / before.max(1.0)).clamp(SMALLEST, LARGEST).round();
                put(face, room, cx - face.size / 2.0, cy - face.size / 2.0, w, h, false);
            } else {
                put(face, room, left + dx, top + dy, w, h, snap);
            }
        });
    }

    // The buttons under the pointer. A pop-up of the bar, so no video shows them. ----

    fn stay(&self) {
        if let Some(wait) = self.leaving.take() {
            wait.remove();
        }
    }

    fn leave(self: &Rc<Self>) {
        self.stay();
        let me = Rc::downgrade(self);
        self.leaving.replace(Some(glib::timeout_add_local_once(Duration::from_millis(350), move || {
            if let Some(stage) = me.upgrade() {
                stage.leaving.take();
                stage.hide_controls();
            }
        })));
    }

    fn show_controls(self: &Rc<Self>, app: &Rc<App>) {
        let Some(bar) = app.bar.borrow().clone() else { return };
        let line = gtk::Box::builder().css_classes(["pill", "row-of-tools"]).build();
        let act = |glyph: &str, name: &'static str, what: fn(&mut Face)| {
            let path: &'static str = match glyph { "mirror" => glyph::MIRROR, "hide" => glyph::CLOSE, _ => glyph::SOFT };
            let tool = options::tool(Kind::Line(path), name);
            let me = Rc::downgrade(app);
            tool.connect_clicked(move |_| if let Some(app) = me.upgrade() { app.change_face(|face, _| what(face)) });
            line.append(&tool);
        };
        act("shape", "Change the shape", |f| {
            f.shape = match f.shape.as_str() { "circle" => "rounded", "rounded" => "square", _ => "circle" }.into();
        });
        act("mirror", "Mirror", |f| f.mirror = !f.mirror);
        act("hide", "Hide my face", |f| f.visible = false);
        let hover = gtk::EventControllerMotion::new();
        let me = Rc::downgrade(self);
        hover.connect_enter(move |_, _, _| if let Some(stage) = me.upgrade() { stage.stay() });
        let me = Rc::downgrade(self);
        hover.connect_leave(move |_| if let Some(stage) = me.upgrade() { stage.leave() });
        line.add_controller(hover);

        let (x, y) = self.sheet.goal(app);
        let size = app.settings.borrow().face.size;
        let above = y + size + 60.0 > self.sheet.height() as f64;
        let pop = bar.private_popover(x + size / 2.0, if above { y } else { y + size }, above);
        pop.set_child(Some(&line));
        pop.popup();
        self.controls.replace(Some(pop));
    }

    fn hide_controls(&self) {
        self.stay();
        if let Some(pop) = self.controls.take() {
            pop.popdown();
            pop.unparent();
        }
    }
}
