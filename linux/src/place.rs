//! Puts windows where they belong: layer shell on Wayland, direct placement on X11.

use gtk::prelude::*;
use gtk::{cairo, gdk};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

pub fn layers() -> bool {
    gtk4_layer_shell::is_supported()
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
        return;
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

/// Only this part of the window takes the pointer. None: all of it goes to what is below.
pub fn touch(window: &impl IsA<gtk::Native>, area: Option<cairo::RectangleInt>) {
    if let Some(surface) = window.surface() {
        surface.set_input_region(Some(&area.map_or_else(cairo::Region::create, |a| cairo::Region::create_rectangle(&a))));
    }
}
