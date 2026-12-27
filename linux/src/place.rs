//! Puts windows where they belong: layer shell on Wayland, direct placement on X11.

use gtk::prelude::*;
use gtk::{cairo, gdk, glib};
use std::env;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

pub fn layers() -> bool {
    thread_local!(static LAYERS: bool = gdk::Display::default().is_some_and(|d| d.type_().name() == "GdkWaylandDisplay") && gtk4_layer_shell::is_supported());
    LAYERS.with(|l| *l)
}

pub fn monitors() -> Vec<gdk::Monitor> {
    let Some(display) = gdk::Display::default() else { return Vec::new() };
    display.monitors().iter::<gdk::Monitor>().flatten().collect()
}

pub fn monitor(name: &str) -> Option<gdk::Monitor> {
    let all = monitors();
    all.iter().find(|m| m.connector().is_some_and(|c| c == name)).or(all.first()).cloned()
}

/// A window above the others that is never in the way of the keyboard.
pub fn float(window: &gtk::Window, name: &str, monitor: Option<&gdk::Monitor>, edges: &[Edge], keyboard: KeyboardMode) {
    window.set_decorated(false);
    if !layers() {
        return x11::float(window, monitor, edges);
    }
    window.init_layer_shell();
    window.set_namespace(Some(name));
    window.set_layer(Layer::Overlay);
    window.set_exclusive_zone(-1);
    window.set_keyboard_mode(keyboard);
    for edge in edges {
        window.set_anchor(*edge, true);
    }
    window.set_monitor(monitor);
}

/// Before GTK starts. A normal Wayland window cannot place itself, and GNOME has no layers.
/// Through X11 it can, and GNOME includes that.
pub fn choose_backend() {
    let gnome = env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_uppercase().contains("GNOME"));
    if gnome && env::var_os("DISPLAY").is_some() && env::var_os("GDK_BACKEND").is_none() {
        // SAFETY: there is only this one thread yet.
        unsafe { env::set_var("GDK_BACKEND", "x11") };
    }
}

/// Move a small window. Used for the peg that the bar hangs from.
pub fn move_to(window: &gtk::Window, x: i32, y: i32) {
    if layers() {
        window.set_margin(Edge::Left, x);
        window.set_margin(Edge::Top, y);
    } else {
        x11::move_to(window, x, y);
    }
}

/// Only this part of the window takes the pointer. None: all of it goes to what is below.
pub fn touch(window: &impl IsA<gtk::Native>, area: Option<cairo::RectangleInt>, corner: f64) {
    if let Some(surface) = window.surface() {
        x11::cut(&surface, area, corner);
        surface.set_input_region(Some(&area.map_or_else(cairo::Region::create, |a| cairo::Region::create_rectangle(&a))));
    }
}

/// X11: windows that the window manager leaves alone, so they stay where they are put.
mod x11 {
    use super::*;
    use gdk4_x11::X11Surface;
    use std::cell::{Cell, OnceCell};
    use x11rb::connection::Connection;
    use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
    use x11rb::protocol::xproto::{
        ChangeWindowAttributesAux, ClipOrdering, ConfigureWindowAux, ConnectionExt as _, Rectangle, StackMode,
    };
    use x11rb::rust_connection::RustConnection;

    thread_local! {
        static LINE: OnceCell<Option<RustConnection>> = const { OnceCell::new() };
    }

    fn with(surface: &gdk::Surface, act: impl FnOnce(&RustConnection, u32, i32)) {
        let Some(xid) = surface.downcast_ref::<X11Surface>().map(|s| s.xid() as u32) else { return };
        LINE.with(|line| {
            if let Some(line) = line.get_or_init(|| x11rb::connect(None).ok().map(|c| c.0)) {
                act(line, xid, surface.scale_factor());
                let _ = line.flush();
            }
        });
    }

    fn put(surface: &gdk::Surface, x: i32, y: i32, size: Option<(i32, i32)>) {
        with(surface, |line, xid, scale| {
            let mut change = ConfigureWindowAux::new().x(x * scale).y(y * scale).stack_mode(StackMode::ABOVE);
            if let Some((w, h)) = size {
                change = change.width((w * scale) as u32).height((h * scale) as u32);
            }
            let _ = line.configure_window(xid, &change);
        });
    }

    pub fn move_to(window: &gtk::Window, x: i32, y: i32) {
        // SAFETY: only this module uses the name, always with this type.
        unsafe {
            match window.data::<Cell<(i32, i32)>>("send-at") {
                Some(at) => at.as_ref().set((x, y)),
                None => window.set_data("send-at", Cell::new((x, y))),
            }
        }
        if let Some(surface) = window.surface() {
            put(&surface, x, y, None);
        }
    }

    pub fn float(window: &gtk::Window, monitor: Option<&gdk::Monitor>, edges: &[Edge]) {
        let room = monitor.map_or(gdk::Rectangle::new(0, 0, 1280, 720), |m| m.geometry());
        let whole = edges.len() == 4;
        if whole {
            window.set_default_size(room.width(), room.height());
        }
        let peg = edges.len() == 2;
        window.connect_realize(move |window| {
            let Some(surface) = window.surface() else { return };
            with(&surface, |line, xid, _| {
                let _ = line.change_window_attributes(xid, &ChangeWindowAttributesAux::new().override_redirect(1));
            });
            if whole {
                cut(&surface, None, 0.0);
            }
        });
        window.connect_map(move |window| {
            let window = window.clone();
            glib::idle_add_local_once(move || {
                let Some(surface) = window.surface() else { return };
                if whole {
                    put(&surface, room.x(), room.y(), Some((room.width(), room.height())));
                } else if peg {
                    // SAFETY: see move_to.
                    let (x, y) = unsafe { window.data::<Cell<(i32, i32)>>("send-at").map_or((0, 0), |at| at.as_ref().get()) };
                    put(&surface, room.x() + x, room.y() + y, None);
                } else {
                    let (w, h) = (window.width(), window.height());
                    put(&surface, room.x() + (room.width() - w) / 2, room.y() + (room.height() - h) / 2, None);
                }
            });
        });
    }

    /// Without a compositor a clear window is black. So cut the window to the shape of the face.
    pub fn cut(surface: &gdk::Surface, area: Option<cairo::RectangleInt>, corner: f64) {
        if surface.display().is_composited() {
            return;
        }
        with(surface, |line, xid, scale| {
            let mut rows = Vec::new();
            if let Some(area) = area {
                let (x, y) = (area.x() * scale, area.y() * scale);
                let (w, h) = (area.width() * scale, area.height() * scale);
                let corner = corner * scale as f64;
                for row in 0..h {
                    let deep = (corner - (row.min(h - 1 - row)) as f64 - 0.5).max(0.0);
                    let cut = (corner - (corner * corner - deep * deep).max(0.0).sqrt()).round() as i32;
                    rows.push(Rectangle { x: (x + cut) as i16, y: (y + row) as i16, width: (w - cut * 2) as u16, height: 1 });
                }
            }
            let _ = line.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, xid, 0, 0, &rows);
        });
    }
}
