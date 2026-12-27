//! Every picture on a button. One set (Lucide, ISC licence) on a 24 unit grid, one line weight.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};

const LINE: f32 = 1.6;

pub const VIDEO: &str = "m16 13 5.223 3.482a.5.5 0 0 0 .777-.416V7.87a.5.5 0 0 0-.752-.432L16 10.5M4 6h10a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z";
pub const VIDEO_OFF: &str = "M10.66 6H14a2 2 0 0 1 2 2v2.5l5.248-3.062A.5.5 0 0 1 22 7.87v8.196M16 16a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h2M2 2l20 20";
pub const MIC: &str = "M12 19v3M19 10v2a7 7 0 0 1-14 0v-2M12 2a3 3 0 0 1 3 3v7a3 3 0 0 1-6 0V5a3 3 0 0 1 3-3z";
pub const MIC_OFF: &str = "M12 19v3M15 9.34V5a3 3 0 0 0-5.68-1.33M16.95 16.95A7 7 0 0 1 5 12v-2M18.89 13.23A7 7 0 0 0 19 12v-2M2 2l20 20M9 9v3a3 3 0 0 0 5.12 2.12";
pub const SETTINGS: &str = "M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915M15 12a3 3 0 0 1-6 0a3 3 0 0 1 6 0z";
pub const CLOSE: &str = "M18 6 6 18M6 6l12 12";
pub const PAUSE: &str = "M8.5 5v14M15.5 5v14";
pub const PLAY: &str = "M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z";
pub const RETRY: &str = "M17.971 4.285A2 2 0 0 1 21 6v12a2 2 0 0 1-3.029 1.715l-9.997-5.998a2 2 0 0 1-.003-3.432zM3 20V4";
pub const TURN_BACK: &str = "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5";
pub const MORE: &str = "M4 12h.01M12 12h.01M20 12h.01";
pub const NEXT: &str = "m9 18 6-6-6-6";
pub const BACK: &str = "m15 18-6-6 6-6";
pub const CHECK: &str = "M20 6 9 17l-5-5";
pub const TRIM: &str = "M9 6a3 3 0 0 1-6 0a3 3 0 0 1 6 0zM8.12 8.12 12 12M20 4 8.12 15.88M9 18a3 3 0 0 1-6 0a3 3 0 0 1 6 0zM14.8 14.8 20 20";
pub const FOLDER: &str = "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z";
pub const UNDO: &str = "M9 14 4 9l5-5M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5 5.5 5.5 0 0 1-5.5 5.5H11";
pub const MARK: &str = "M17 3a2 2 0 0 1 2 2v15a1 1 0 0 1-1.496.868l-4.512-2.578a2 2 0 0 0-1.984 0l-4.512 2.578A1 1 0 0 1 5 20V5a2 2 0 0 1 2-2z";
pub const DELETE: &str = "M10 11v6M14 11v6M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M3 6h18M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2";
pub const MIRROR: &str = "M12 20v2M12 14v2M12 8v2M12 2v2M8 7l-5.3 9.3A.5.5 0 0 0 3.1 17H8zM16 7l5.3 9.3a.5.5 0 0 1-.4.7H16z";
pub const NOTES: &str = "M21 9a2.4 2.4 0 0 0-.706-1.706l-3.588-3.588A2.4 2.4 0 0 0 15 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2zM15 3v5a1 1 0 0 0 1 1h5";
pub const SOFT: &str = "M8 3h8a5 5 0 0 1 5 5v8a5 5 0 0 1-5 5H8a5 5 0 0 1-5-5V8a5 5 0 0 1 5-5z";

pub const RED: &str = "#e5484d";

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Line(&'static str),
    /// The curved arrow with the number of seconds inside.
    Rewind(u32),
    Record,
    Stop,
    /// The microphone with a ring that follows the voice.
    Voice { muted: bool },
}

mod imp {
    use super::*;

    pub struct Glyph {
        pub kind: Cell<Kind>,
        pub level: Cell<f32>,
        pub size: Cell<i32>,
        pub drawn: RefCell<Option<gsk::Path>>,
    }

    impl Default for Glyph {
        fn default() -> Self {
            Glyph { kind: Cell::new(Kind::Record), level: Cell::new(0.0), size: Cell::new(20), drawn: RefCell::default() }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Glyph {
        const NAME: &'static str = "SendGlyph";
        type Type = super::Glyph;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Glyph {}

    impl WidgetImpl for Glyph {
        fn measure(&self, _way: gtk::Orientation, _for: i32) -> (i32, i32, i32, i32) {
            let size = match self.kind.get() {
                Kind::Record | Kind::Voice { .. } => 40,
                _ => self.size.get(),
            };
            (size, size, -1, -1)
        }

        fn snapshot(&self, pen: &gtk::Snapshot) {
            let it = self.obj();
            let ink = it.color();
            let (w, h) = (it.width() as f32, it.height() as f32);
            let middle = graphene::Point::new(w / 2.0, h / 2.0);
            let red = gdk::RGBA::parse(RED).unwrap();
            pen.save();
            pen.translate(&middle);
            match self.kind.get() {
                Kind::Line(path) => self.line(pen, path, self.size.get() as f32, &ink),
                Kind::Rewind(seconds) => {
                    let size = self.size.get() as f32 + 2.0;
                    self.line(pen, TURN_BACK, size, &ink);
                    let words = it.create_pango_layout(Some(&seconds.to_string()));
                    let mut font = it.pango_context().font_description().unwrap_or_default();
                    font.set_weight(gtk::pango::Weight::Bold);
                    font.set_absolute_size(if seconds < 10 { 9.0 } else { 7.5 } * gtk::pango::SCALE as f64);
                    words.set_font_description(Some(&font));
                    let (ink_box, _) = words.pixel_extents();
                    let x = -(ink_box.x() as f32) - ink_box.width() as f32 / 2.0;
                    let y = -(ink_box.y() as f32) - ink_box.height() as f32 / 2.0;
                    pen.translate(&graphene::Point::new(x + 0.2, y));
                    pen.append_layout(&words, &ink);
                }
                Kind::Record => {
                    ring(pen, 15.25, 1.5, 0.0, 1.0, &ink.with_alpha(ink.alpha() * 0.28));
                    disc(pen, 11.5, &red);
                }
                Kind::Stop => {
                    let square = graphene::Rect::new(-7.0, -7.0, 14.0, 14.0);
                    pen.push_rounded_clip(&gsk::RoundedRect::from_rect(square, 3.5));
                    pen.append_color(&red, &square);
                    pen.pop();
                }
                Kind::Voice { muted } => {
                    self.line(pen, if muted { MIC_OFF } else { MIC }, 18.0, &ink);
                    if !muted {
                        ring(pen, 15.25, 1.5, 0.0, 1.0, &ink.with_alpha(ink.alpha() * 0.14));
                        let level = self.level.get().clamp(0.0, 1.0);
                        if level > 0.01 {
                            // Grows from the bottom, the same on both sides.
                            ring(pen, 15.25, 2.0, 0.25 - level / 2.0, level, &ink);
                        }
                    }
                }
            }
            pen.restore();
        }
    }

    impl Glyph {
        fn line(&self, pen: &gtk::Snapshot, path: &str, size: f32, ink: &gdk::RGBA) {
            let mut drawn = self.drawn.borrow_mut();
            let path = drawn.get_or_insert_with(|| gsk::Path::parse(path).expect("a good path"));
            let grow = size / 24.0;
            pen.save();
            pen.scale(grow, grow);
            pen.translate(&graphene::Point::new(-12.0, -12.0));
            let weight = if self.kind.get() == Kind::Line(MORE) { LINE * 1.5 } else { LINE };
            let stroke = gsk::Stroke::new(weight / grow);
            stroke.set_line_cap(gsk::LineCap::Round);
            stroke.set_line_join(gsk::LineJoin::Round);
            pen.append_stroke(path, &stroke, ink);
            pen.restore();
        }
    }
}

fn disc(pen: &gtk::Snapshot, radius: f32, ink: &gdk::RGBA) {
    let path = gsk::PathBuilder::new();
    path.add_circle(&graphene::Point::zero(), radius);
    pen.append_fill(&path.to_path(), gsk::FillRule::Winding, ink);
}

/// A part of a circle. `from` and `part` are turns: 0 is at the right, 0.25 at the bottom.
pub fn ring(pen: &gtk::Snapshot, radius: f32, weight: f32, from: f32, part: f32, ink: &gdk::RGBA) {
    let path = gsk::PathBuilder::new();
    if part >= 0.999 {
        path.add_circle(&graphene::Point::zero(), radius);
    } else {
        let at = |turn: f32| {
            let angle = turn * std::f32::consts::TAU;
            (radius * angle.cos(), radius * angle.sin())
        };
        let (x, y) = at(from);
        path.move_to(x, y);
        let (x, y) = at(from + part);
        path.svg_arc_to(radius, radius, 0.0, part > 0.5, true, x, y);
    }
    let stroke = gsk::Stroke::new(weight);
    stroke.set_line_cap(gsk::LineCap::Round);
    pen.append_stroke(&path.to_path(), &stroke, ink);
}

glib::wrapper! {
    pub struct Glyph(ObjectSubclass<imp::Glyph>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Glyph {
    pub fn new(kind: Kind, size: i32) -> Glyph {
        let made: Glyph = glib::Object::new();
        made.imp().kind.set(kind);
        made.imp().size.set(size);
        made.set_halign(gtk::Align::Center);
        made.set_valign(gtk::Align::Center);
        made
    }

    pub fn set_kind(&self, kind: Kind) {
        if self.imp().kind.replace(kind) != kind {
            self.imp().drawn.replace(None);
            self.queue_draw();
        }
    }

    pub fn set_level(&self, level: f32) {
        let old = self.imp().level.get();
        let next = if level > old { level } else { old * 0.8 + level * 0.2 };
        if (next - old).abs() > 0.004 {
            self.imp().level.set(next);
            self.queue_draw();
        }
    }
}
