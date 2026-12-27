//! What opens beside the bar: the settings and the "more" list. One column of plain rows.

use crate::app::{App, State};
use crate::glyph::{self, Glyph, Kind};
use crate::{keys, place};
use gtk::prelude::*;
use gtk::{gio, glib};
use send_core::Settings;
use std::path::Path;
use std::rc::Rc;

pub fn tool(kind: Kind, name: &str) -> gtk::Button {
    let made = gtk::Button::builder().child(&Glyph::new(kind, 20)).tooltip_text(name).build();
    made.add_css_class("tool");
    made.update_property(&[gtk::accessible::Property::Label(name)]);
    made
}

pub fn small(path: &'static str, name: &str) -> gtk::Button {
    let made = gtk::Button::builder().child(&Glyph::new(Kind::Line(path), 16)).build();
    made.add_css_class("small");
    made.update_property(&[gtk::accessible::Property::Label(name)]);
    made
}

fn label(words: &str) -> gtk::Label {
    gtk::Label::builder().label(words).xalign(0.0).hexpand(true).build()
}

fn value(words: &str) -> gtk::Label {
    gtk::Label::builder().label(words).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(18)
        .css_classes(["value"]).build()
}

fn row(items: &[&gtk::Widget]) -> gtk::Button {
    let line = gtk::Box::builder().spacing(10).build();
    for item in items {
        line.append(*item);
    }
    gtk::Button::builder().child(&line).css_classes(["row"]).build()
}

#[derive(Clone)]
struct Pages {
    app: Rc<App>,
    list: gtk::Box,
}

type Choice = (String, Box<dyn Fn(&mut Settings)>);

impl Pages {
    fn clear(&self) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        if let Some(bar) = &*self.app.bar.borrow() {
            bar.typing(false);
        }
    }

    fn head(&self, title: &str, back: fn(&Pages)) {
        let line = gtk::Box::builder().spacing(4).css_classes(["head", "with-back"]).build();
        let button = small(glyph::BACK, "Back");
        let me = self.clone();
        button.connect_clicked(move |_| back(&me));
        line.append(&button);
        line.append(&label(title));
        self.list.append(&line);
    }

    /// A row that opens a page: its name at the left, the choice of now at the right.
    fn opens(&self, name: &str, now: &str, open: impl Fn(&Pages) + 'static) {
        let line = row(&[label(name).upcast_ref(), value(now).upcast_ref(),
                         Glyph::new(Kind::Line(glyph::NEXT), 14).upcast_ref()]);
        if name == "Microphone" && now != "Off" && let Some(bar) = &*self.app.bar.borrow() {
            let level = Glyph::new(Kind::Level, 20);
            let inside = line.child().and_downcast::<gtk::Box>().expect("a row");
            inside.insert_child_after(&level, inside.first_child().as_ref());
            bar.show_voice(Some(level));
        }
        let me = self.clone();
        line.connect_clicked(move |_| open(&me));
        self.list.append(&line);
    }

    fn choices(&self, title: &'static str, now: &str, all: Vec<Choice>, back: fn(&Pages), then: fn(&Rc<App>)) {
        self.clear();
        self.head(title, back);
        for (name, set) in all {
            let line = row(&[label(&name).upcast_ref()]);
            if name == now {
                let inside = line.child().and_downcast::<gtk::Box>().expect("a row");
                inside.append(&Glyph::new(Kind::Line(glyph::CHECK), 16));
            }
            let me = self.clone();
            line.connect_clicked(move |_| {
                me.app.change(|s| set(s));
                then(&me.app);
                back(&me);
            });
            self.list.append(&line);
        }
    }

    /// A row that picks one of a few values.
    fn pick<T: Clone + PartialEq + 'static>(&self, name: &'static str, all: &[(&str, T)], now: T, back: fn(&Pages),
                                            set: fn(&mut Settings, T)) {
        let all: Vec<(String, T)> = all.iter().map(|(n, v)| ((*n).to_owned(), v.clone())).collect();
        let shown = all.iter().find(|(_, v)| *v == now).map(|(n, _)| n.clone()).unwrap_or_default();
        let words = shown.clone();
        self.opens(name, &shown, move |me| {
            let all = all.iter().cloned()
                .map(|(n, v)| (n, Box::new(move |s: &mut Settings| set(s, v.clone())) as Box<dyn Fn(&mut Settings)>))
                .collect();
            me.choices(name, &words, all, back, |_| {});
        });
    }

    /// What is needed less often while it records.
    fn actions(&self) {
        self.clear();
        let app = &self.app;
        let studio = app.studio();
        let muted = app.settings.borrow().muted;
        let add = |path: &'static str, name: &str, key: &str, on: bool, act: fn(&Rc<App>)| {
            let line = row(&[Glyph::new(Kind::Line(path), 18).upcast_ref(), label(name).upcast_ref(),
                             value(&keys::shortcut(key).filter(|_| !key.is_empty()).unwrap_or_default()).upcast_ref()]);
            line.set_sensitive(on);
            let app = app.clone();
            line.connect_clicked(move |_| {
                if let Some(bar) = &*app.bar.borrow() {
                    bar.close_side();
                }
                act(&app);
            });
            self.list.append(&line);
        };
        add(if muted { glyph::MIC } else { glyph::MIC_OFF }, if muted { "Unmute" } else { "Mute" }, "mute", true, |a| a.mute());
        add(glyph::MARK, "Mark this point", "mark", true, |a| a.mark());
        if !studio.markers().is_empty() {
            add(glyph::TURN_BACK, "Go back to the mark", "", true, |a| a.rewind_to_mark());
        }
        if studio.can_undo() {
            add(glyph::UNDO, "Undo the rewind", "", true, |a| a.undo());
        }
        if !app.settings.borrow().notes.trim().is_empty() {
            add(glyph::NOTES, "My notes", "", true, |a| if let Some(bar) = &*a.bar.borrow() { bar.notes() });
        }
        add(glyph::DELETE, "Delete this take", "", true, |a| a.discard());
    }

    fn main(&self) {
        self.clear();
        let s = self.app.settings.borrow().clone();
        let (cameras, microphones) = self.app.devices.borrow().clone();
        for (name, now, first, none, found, set) in [
            ("Camera", s.camera.clone(), ("auto", "Automatic"), "Off", cameras, (|s, id| s.camera = id) as fn(&mut Settings, String)),
            ("Microphone", s.microphone.clone(), ("default", "Automatic"), "Off", microphones, |s, id| s.microphone = id),
        ] {
            let mut all: Vec<(String, String)> = found.into_iter().map(|d| (d.name, d.id)).collect();
            all.insert(0, (first.1.into(), first.0.into()));
            all.push((none.into(), "none".into()));
            let shown = all.iter().find(|(_, id)| *id == now).map_or(first.1, |(n, _)| n).to_owned();
            let words = shown.clone();
            self.opens(name, &shown, move |me| {
                let all = all.iter().cloned()
                    .map(|(n, id)| (n, Box::new(move |s: &mut Settings| set(s, id.clone())) as Box<dyn Fn(&mut Settings)>))
                    .collect();
                me.choices(name, &words, all, Pages::main, |app| app.open_devices());
            });
        }
        let line = gtk::Box::builder().spacing(10).css_classes(["plain-row"]).build();
        let switch = gtk::Switch::builder().active(s.system_sound).valign(gtk::Align::Center).build();
        switch.update_property(&[gtk::accessible::Property::Label("System sound")]);
        let app = self.app.clone();
        switch.connect_active_notify(move |switch| {
            app.change(|s| s.system_sound = switch.is_active());
            app.open_devices();
        });
        line.append(&label("System sound"));
        line.append(&switch);
        self.list.append(&line);

        self.pick("Quality", &[("Small file", "small".to_owned()), ("Good", "good".into()), ("Best", "best".into())],
                  s.quality.clone(), Pages::main, |s, v| s.quality = v);
        self.pick("Size limit", &[("No limit", 0.0), ("25 MB", 25.0), ("50 MB", 50.0), ("100 MB", 100.0),
                                  ("200 MB", 200.0), ("500 MB", 500.0)], s.limit_mb, Pages::main, |s, v| s.limit_mb = v);
        self.pick("Countdown", &[("Off", 0), ("3 seconds", 3), ("5 seconds", 5), ("10 seconds", 10)], s.countdown,
                  Pages::main, |s, v| s.countdown = v);
        self.pick("Rewind", &[("3 seconds", 3.0), ("5 seconds", 5.0), ("10 seconds", 10.0), ("15 seconds", 15.0)],
                  s.rewind_seconds, Pages::main, |s, v| s.rewind_seconds = v);
        let folder = s.save_folder();
        self.opens("Folder", &folder.file_name().unwrap_or_default().to_string_lossy(), |me| me.folder());
        self.opens("More", "", Pages::more_settings);
    }

    fn folder(&self) {
        let dialog = gtk::FileDialog::builder().title("Where should the videos go?").modal(false).build();
        let folder = self.app.settings.borrow().save_folder();
        dialog.set_initial_folder(folder.ancestors().find(|p| p.exists()).map(gio::File::for_path).as_ref());
        let me = self.clone();
        dialog.select_folder(gtk::Window::NONE, gio::Cancellable::NONE, move |chosen| {
            if let Some(path) = chosen.ok().and_then(|f| f.path()) {
                me.app.change(|s| s.folder = path.to_string_lossy().into_owned());
                me.main();
            }
        });
    }

    fn more_settings(&self) {
        self.clear();
        self.head("More", Pages::main);
        let s = self.app.settings.borrow().clone();
        let what = match s.record.as_str() { "area" => "An area", "window" => "One window", _ => "The whole screen" };
        self.opens("Record", what, Pages::record);
        let screens: Vec<String> = place::monitors().iter().filter_map(|m| m.connector()).map(Into::into).collect();
        if screens.len() > 1 {
            let now = self.app.monitor().and_then(|m| m.connector()).map(Into::into).unwrap_or_default();
            let shown: String = now;
            let words = shown.clone();
            self.opens("Screen", &shown, move |me| {
                let all = screens.iter().cloned()
                    .map(|n| (n.clone(), Box::new(move |s: &mut Settings| s.monitor = n.clone()) as Box<dyn Fn(&mut Settings)>))
                    .collect();
                me.choices("Screen", &words, all, Pages::more_settings, |app| app.changed_place());
            });
        }
        self.pick("Resolution", &[("Full", "full".to_owned()), ("1080p", "1080".into()), ("720p", "720".into())],
                  s.resolution.clone(), Pages::more_settings, |s, v| s.resolution = v);
        self.pick("Frame rate", &[("24", 24), ("30", 30), ("60", 60)], s.fps, Pages::more_settings, |s, v| s.fps = v);
        self.pick("Planned length", &[("None", 0.0), ("1 minute", 1.0), ("2 minutes", 2.0), ("3 minutes", 3.0),
                                      ("5 minutes", 5.0), ("10 minutes", 10.0), ("15 minutes", 15.0)],
                  s.planned_minutes, Pages::more_settings, |s, v| s.planned_minutes = v);
        self.opens("Notes", "", Pages::notes);
        self.opens("Earlier takes", "", Pages::takes);
        self.opens("Shortcut keys", "", Pages::keys);
    }

    fn record(&self) {
        self.clear();
        self.head("Record", Pages::more_settings);
        let now = self.app.settings.borrow().record.clone();
        for (id, name) in [("screen", "The whole screen"), ("area", "An area"), ("window", "One window")] {
            let line = row(&[label(name).upcast_ref()]);
            if now == id {
                line.child().and_downcast::<gtk::Box>().expect("a row").append(&Glyph::new(Kind::Line(glyph::CHECK), 16));
            }
            let me = self.clone();
            line.connect_clicked(move |_| match id {
                "area" => crate::area::choose(&me.app),
                "window" if !send_engine::windows().is_empty() => me.windows(),
                _ => {
                    me.app.change(|s| s.record = id.into());
                    me.app.changed_place();
                }
            });
            self.list.append(&line);
        }
    }

    fn windows(&self) {
        self.clear();
        self.head("Which window?", Pages::record);
        for window in send_engine::windows() {
            let name = label(&window.name);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            name.set_max_width_chars(30);
            let line = row(&[name.upcast_ref()]);
            let me = self.clone();
            line.connect_clicked(move |_| {
                me.app.window.replace(Some(window.clone()));
                me.app.change(|s| s.record = "window".into());
                me.app.changed_place();
            });
            self.list.append(&line);
        }
    }

    fn notes(&self) {
        self.clear();
        self.head("Notes", Pages::more_settings);
        let text = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar).accepts_tab(false)
            .height_request(180).margin_start(6).margin_end(6).margin_bottom(6).build();
        text.buffer().set_text(&self.app.settings.borrow().notes);
        let app = self.app.clone();
        text.buffer().connect_changed(move |b| {
            let words = b.text(&b.start_iter(), &b.end_iter(), false).to_string();
            app.change(|s| s.notes = words);
        });
        self.list.append(&text);
        if let Some(bar) = &*self.app.bar.borrow() {
            bar.typing(true);
        }
        text.grab_focus();
    }

    fn takes(&self) {
        self.clear();
        self.head("Earlier takes", Pages::more_settings);
        let takes = send_engine::earlier_takes(&self.app.settings.borrow().takes_folder());
        if takes.is_empty() {
            self.list.append(&gtk::Label::builder().label("None").xalign(0.0).css_classes(["plain-row", "value"]).build());
        }
        for take in takes.into_iter().take(8) {
            let when = glib::DateTime::from_unix_local(take.created as i64).and_then(|t| t.format("%e %b, %H:%M"));
            let line = row(&[label(when.as_deref().unwrap_or("").trim()).upcast_ref(),
                             value(&send_core::clock(take.seconds)).upcast_ref()]);
            let me = self.clone();
            line.connect_clicked(move |_| me.app.studio().save_take(take.folder.clone()));
            self.list.append(&line);
        }
    }

    fn keys(&self) {
        self.clear();
        self.head("Shortcut keys", Pages::more_settings);
        if keys::shortcut("go").is_some() {
            for (name, _, words, _) in keys::KEYS {
                let line = gtk::Box::builder().spacing(10).css_classes(["plain-row"]).build();
                line.append(&label(words));
                line.append(&value(&keys::shortcut(name).unwrap_or_default()));
                self.list.append(&line);
            }
            return;
        }
        let on_niri = keys::on_niri();
        self.list.append(&gtk::Label::builder().wrap(true).xalign(0.0).max_width_chars(34).css_classes(["words"]).label(
            if on_niri { "Send adds one small file to your niri settings and makes a backup first." }
            else { "Set these commands as keys in your desktop's keyboard settings." }).build());
        if on_niri {
            let line = row(&[label("Turn on the keys").upcast_ref()]);
            let me = self.clone();
            line.connect_clicked(move |_| match keys::add() {
                Ok(_) => me.app.changed_place(),
                Err(why) => me.app.tell(&why),
            });
            self.list.append(&line);
        } else {
            for (name, _, words, _) in keys::KEYS {
                let line = gtk::Box::builder().spacing(10).css_classes(["plain-row"]).build();
                line.append(&label(words));
                line.append(&value(&format!("send {name}")));
                self.list.append(&line);
            }
        }
    }
}

fn pages(app: &Rc<App>) -> Pages {
    let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).width_request(288).css_classes(["panel"]).build();
    Pages { app: app.clone(), list }
}

/// Before a recording: the settings. During one: what is useful then, and the settings one step away.
pub fn settings(app: &Rc<App>) -> gtk::Box {
    let pages = pages(app);
    if app.state.get() == State::Ready { pages.main() } else { pages.actions() }
    pages.list
}

pub fn show_in_folder(path: &Path) {
    let file = gio::File::for_path(path);
    gtk::FileLauncher::new(Some(&file)).open_containing_folder(gtk::Window::NONE, gio::Cancellable::NONE, |_| {});
}
