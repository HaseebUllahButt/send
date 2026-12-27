//! Dark and light, as the desktop says, and whether things may move.

use gtk::gio::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::Cell;

const LIGHT: &[(&str, &str)] = &[
    ("$face", "#fcfcfd"), ("$ink", "#1c1d20"), ("$soft", "#5f636b"), ("$hair", "rgb(0 0 0 / 9%)"),
    ("$lift", "rgb(0 0 0 / 6%)"), ("$press", "rgb(0 0 0 / 12%)"), ("$shade", "rgb(20 22 28 / 18%)"),
    ("$near", "#a35200"), ("$red", "#d93d42"),
];
const DARK: &[(&str, &str)] = &[
    ("$face", "#232428"), ("$ink", "#f3f3f5"), ("$soft", "#a9acb4"), ("$hair", "rgb(255 255 255 / 10%)"),
    ("$lift", "rgb(255 255 255 / 9%)"), ("$press", "rgb(255 255 255 / 16%)"), ("$shade", "rgb(0 0 0 / 42%)"),
    ("$near", "#ffb224"), ("$red", "#e5484d"),
];

thread_local! {
    static STYLE: gtk::CssProvider = gtk::CssProvider::new();
    static IS_DARK: Cell<Option<bool>> = const { Cell::new(None) };
}

fn desktop() -> Option<gio::Settings> {
    let known = gio::SettingsSchemaSource::default()?.lookup("org.gnome.desktop.interface", true)?;
    known.has_key("color-scheme").then(|| gio::Settings::new("org.gnome.desktop.interface"))
}

fn wanted(desktop: Option<&gio::Settings>) -> bool {
    match std::env::var("SEND_THEME").as_deref() {
        Ok("dark") => return true,
        Ok("light") => return false,
        _ => {}
    }
    match desktop.map(|d| d.string("color-scheme")) {
        Some(way) => way == "prefer-dark",
        None => gtk::Settings::default().is_some_and(|s| s.is_gtk_application_prefer_dark_theme()),
    }
}

fn apply(dark: bool) {
    if IS_DARK.replace(Some(dark)) == Some(dark) {
        return;
    }
    let mut style = include_str!("style.css").to_owned();
    for (name, value) in if dark { DARK } else { LIGHT } {
        style = style.replace(name, value);
    }
    STYLE.with(|provider| provider.load_from_string(&style));
}

pub fn start() {
    let desktop = desktop();
    apply(wanted(desktop.as_ref()));
    STYLE.with(|provider| {
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().expect("a display"), provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    });
    if let Some(desktop) = desktop {
        desktop.connect_changed(Some("color-scheme"), |d, _| apply(wanted(Some(d))));
        std::mem::forget(desktop); // it watches for as long as the app runs
    }
}

/// Newer desktops tell the theme through the portal. Asked after the bar is on the screen.
pub fn ask_portal() {
    if std::env::var_os("SEND_THEME").is_some() {
        return;
    }
    glib::spawn_future_local(async {
        let Ok(proxy) = gio::DBusProxy::for_bus_future(
            gio::BusType::Session, gio::DBusProxyFlags::DO_NOT_LOAD_PROPERTIES, None, "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings").await else { return };
        proxy.connect_local("g-signal", false, |values| {
            let found = values[3].get::<glib::Variant>().ok()?;
            let (space, name, value) = found.get::<(String, String, glib::Variant)>()?;
            if space == "org.freedesktop.appearance" && name == "color-scheme" {
                scheme(&value);
            }
            None
        });
        let asked = ("org.freedesktop.appearance", "color-scheme").to_variant();
        if let Ok(answer) = proxy.call_future("Read", Some(&asked), gio::DBusCallFlags::NONE, 2000).await {
            scheme(&answer.child_value(0));
        }
        std::mem::forget(proxy);
    });
}

fn scheme(value: &glib::Variant) {
    let mut value = value.clone();
    while let Some(inside) = value.as_variant() {
        value = inside;
    }
    match value.get::<u32>() {
        Some(1) => apply(true),
        Some(2) => apply(false),
        _ => {}
    }
}

pub fn moves() -> bool {
    gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations())
}
