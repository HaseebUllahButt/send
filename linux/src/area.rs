//! Draw a box around the part of the screen to record.

use crate::app::App;
use crate::place;
use gtk::prelude::*;
use gtk::{gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode};
use std::cell::Cell;
use std::rc::Rc;

pub fn choose(app: &Rc<App>) {
    app.close();
    let window = gtk::Window::builder().title("Choose an area").build();
    window.add_css_class("clear");
    let monitor = app.monitor();
    place::float(&window, "send-area", monitor.as_ref(), &[Edge::Left, Edge::Right, Edge::Top, Edge::Bottom],
                 KeyboardMode::Exclusive);
    if !place::layers() && let Some(monitor) = &monitor {
        window.fullscreen_on_monitor(monitor);
    }
    let box_: Rc<Cell<Option<[f64; 4]>>> = Rc::default();
    let sheet = gtk::DrawingArea::builder().hexpand(true).vexpand(true).build();
    sheet.set_cursor_from_name(Some("crosshair"));
    let seen = box_.clone();
    sheet.set_draw_func(move |area, pen, w, h| {
        let (w, h) = (w as f64, h as f64);
        pen.set_source_rgba(0.07, 0.07, 0.08, 0.5);
        pen.set_fill_rule(gtk::cairo::FillRule::EvenOdd);
        pen.rectangle(0.0, 0.0, w, h);
        let (words, x, y) = match seen.get() {
            Some([l, t, r, b]) => {
                pen.rectangle(l, t, r - l, b - t);
                (format!("{:.0} × {:.0}", r - l, b - t), (l + r) / 2.0, (t + b) / 2.0)
            }
            None => ("Drag a box around the part to record. Press Esc to cancel.".to_owned(), w / 2.0, h / 2.0),
        };
        let _ = pen.fill();
        if let Some([l, t, r, b]) = seen.get() {
            pen.set_source_rgb(1.0, 1.0, 1.0);
            pen.set_line_width(1.5);
            pen.rectangle(l, t, r - l, b - t);
            let _ = pen.stroke();
        }
        let layout = area.create_pango_layout(Some(&words));
        let mut font = area.pango_context().font_description().unwrap_or_default();
        font.set_absolute_size(16.0 * gtk::pango::SCALE as f64);
        layout.set_font_description(Some(&font));
        let (wide, high) = layout.pixel_size();
        let (left, top) = (x - wide as f64 / 2.0, y - high as f64 / 2.0);
        pen.set_source_rgba(0.09, 0.09, 0.105, 0.9);
        pen.rectangle(left - 14.0, top - 8.0, wide as f64 + 28.0, high as f64 + 16.0);
        let _ = pen.fill();
        pen.set_source_rgb(1.0, 1.0, 1.0);
        pen.move_to(left, top);
        pangocairo::functions::show_layout(pen, &layout);
    });
    let drag = gtk::GestureDrag::new();
    let (to, area) = (box_.clone(), sheet.clone());
    drag.connect_drag_update(move |gesture, dx, dy| {
        let (x, y) = gesture.start_point().unwrap_or_default();
        let (w, h) = (area.width() as f64, area.height() as f64);
        to.set(Some([x.min(x + dx).max(0.0), y.min(y + dy).max(0.0), x.max(x + dx).min(w), y.max(y + dy).min(h)]));
        area.queue_draw();
    });
    let (me, window_, area) = (app.clone(), window.clone(), sheet.clone());
    drag.connect_drag_end(move |_, _, _| {
        let (w, h) = (area.width() as f64, area.height() as f64);
        match box_.get() {
            Some([l, t, r, b]) if r - l >= 160.0 && b - t >= 120.0 => {
                me.change(|s| (s.area, s.record) = (Some([l / w, t / h, r / w, b / h]), "area".into()));
                window_.destroy();
                me.changed_place();
            }
            _ => {
                box_.set(None); // too small to be meant
                area.queue_draw();
            }
        }
    });
    sheet.add_controller(drag);
    let keys = gtk::EventControllerKey::new();
    let (me, window_) = (app.clone(), window.clone());
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            window_.destroy();
            me.changed_place();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    window.set_child(Some(&sheet));
    window.present();
}
