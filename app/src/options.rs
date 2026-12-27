//! The settings beside the bar: one column of plain rows. A row opens a page, or does one thing.

use crate::app::State;
use crate::bar::high;
use crate::glyph;
use crate::keys;
use crate::say::{Change, Out, Say, Then};
use crate::theme::{SHADE, SMALL, STRONG, WORDS, letters, look, sheet};
use rune::{Cx, El, Icon, ScrollSpec, TextStyle, col, el, row, text};
use send_core::{Settings, TakeInfo};
use send_engine::Device;
use std::sync::Arc;

pub const WIDE: f32 = 300.0;
const ROW: f32 = 38.0;
const PAD: f32 = 6.0;

#[derive(Clone, PartialEq, Debug)]
pub enum Page {
    Main,
    /// During a recording.
    Now,
    Camera,
    Microphone,
    Quality,
    Limit,
    Countdown,
    Rewind,
    More,
    Record,
    Windows,
    Screen,
    Resolution,
    Rate,
    Length,
    Takes,
    Keys,
    /// Something the owner must know.
    Words(String),
}

/// All that the pages show.
pub struct Side {
    pub page: Page,
    pub settings: Settings,
    pub state: State,
    pub cameras: Vec<Device>,
    pub microphones: Vec<Device>,
    pub windows: Vec<Device>,
    pub screens: Vec<String>,
    pub screen: String,
    pub takes: Vec<TakeInfo>,
    /// Each command and its key. Empty when the keys are not on.
    pub keys: Vec<(&'static str, String)>,
    pub on_niri: bool,
    pub has_mark: bool,
    pub can_undo: bool,
    /// The notes would not be in the video.
    pub private: bool,
    pub level: f32,
    pub out: Out,
}

enum Item {
    Head(&'static str, Page),
    Open(&'static str, String, Page),
    Do(Option<&'static Icon>, String, String, Say),
    Pick(String, bool, Say),
    Switch(&'static str, bool, Say),
    Pair(String, String),
    Words(String),
    Say(String),
}

impl Item {
    fn high(&self) -> f32 {
        match self {
            Item::Words(words) => high(words, WIDE - 36.0, 13.5) + 14.0,
            Item::Say(words) => (high(words, WIDE - 72.0, 13.5) + 14.0).max(ROW),
            _ => ROW,
        }
    }
}

type Choices<T> = &'static [(&'static str, T)];
const QUALITY: Choices<&str> = &[("Small file", "small"), ("Good", "good"), ("Best", "best")];
const LIMIT: Choices<f64> = &[("No limit", 0.0), ("25 MB", 25.0), ("50 MB", 50.0), ("100 MB", 100.0), ("200 MB", 200.0), ("500 MB", 500.0)];
const COUNTDOWN: Choices<u32> = &[("Off", 0), ("3 seconds", 3), ("5 seconds", 5), ("10 seconds", 10)];
const REWIND: Choices<f64> = &[("3 seconds", 3.0), ("5 seconds", 5.0), ("10 seconds", 10.0), ("15 seconds", 15.0)];
const RESOLUTION: Choices<&str> = &[("Full", "full"), ("1080p", "1080"), ("720p", "720")];
const RATE: Choices<u32> = &[("24", 24), ("30", 30), ("60", 60)];
const LENGTH: Choices<f64> = &[("None", 0.0), ("1 minute", 1.0), ("2 minutes", 2.0), ("3 minutes", 3.0), ("5 minutes", 5.0),
    ("10 minutes", 10.0), ("15 minutes", 15.0)];
const RECORD: Choices<&str> = &[("The whole screen", "screen"), ("An area", "area"), ("One window", "window")];

fn shown<T: PartialEq>(all: Choices<T>, now: &T) -> String {
    all.iter().find(|(_, v)| v == now).map_or("", |(n, _)| n).to_owned()
}

fn named(all: Choices<&'static str>, now: &str) -> String {
    all.iter().find(|(_, v)| *v == now).map_or("", |(n, _)| n).to_owned()
}

fn picks<T: PartialEq + Copy + Send + Sync + 'static>(
    all: Choices<T>, now: T, back: Page, set: fn(&mut Settings, T),
) -> Vec<Item> {
    all.iter().map(|&(name, value)| {
        let change: Change = Arc::new(move |s| set(s, value));
        Item::Pick(name.into(), value == now, Say::Set(change, Then::Nothing, back.clone()))
    }).collect()
}

fn devices(s: &Side, camera: bool) -> Vec<(String, String)> {
    let (first, found) = if camera { ("auto", &s.cameras) } else { ("default", &s.microphones) };
    let mut all = vec![("Automatic".to_owned(), first.to_owned())];
    all.extend(found.iter().map(|d| (d.name.clone(), d.id.clone())));
    all.push(("Off".into(), "none".into()));
    all
}

fn device_now(s: &Side, camera: bool) -> String {
    let now = if camera { &s.settings.camera } else { &s.settings.microphone };
    devices(s, camera).into_iter().find(|(_, id)| id == now).map_or("Automatic".into(), |(name, _)| name)
}

fn key(s: &Side, name: &str) -> String {
    s.keys.iter().find(|k| k.0 == name).map(|k| k.1.clone()).unwrap_or_default()
}

fn items(s: &Side) -> Vec<Item> {
    let now = &s.settings;
    let act = |which, name: &str, key: String, say| Item::Do(Some(which), name.into(), key, say);
    let mut all = Vec::new();
    match &s.page {
        Page::Main => {
            let sound = now.system_sound;
            all.push(Item::Open("Camera", device_now(s, true), Page::Camera));
            all.push(Item::Open("Microphone", device_now(s, false), Page::Microphone));
            if !cfg!(target_os = "macos") {
                all.push(Item::Switch("System sound", sound,
                    Say::Set(Arc::new(move |s| s.system_sound = !sound), Then::Devices, Page::Main)));
            }
            all.push(Item::Open("Quality", named(QUALITY, &now.quality), Page::Quality));
            all.push(Item::Open("Size limit", shown(LIMIT, &now.limit_mb), Page::Limit));
            all.push(Item::Open("Countdown", shown(COUNTDOWN, &now.countdown), Page::Countdown));
            all.push(Item::Open("Rewind", shown(REWIND, &now.rewind_seconds), Page::Rewind));
            let folder = now.save_folder().file_name().unwrap_or_default().to_string_lossy().into_owned();
            all.push(Item::Do(None, "Folder".into(), folder, Say::Folder));
            all.push(Item::Open("More", String::new(), Page::More));
        }
        Page::Now => {
            let muted = now.muted;
            all.push(act(if muted { &glyph::MIC } else { &glyph::MIC_OFF }, if muted { "Unmute" } else { "Mute" }, key(s, "mute"), Say::Do("mute")));
            all.push(act(&glyph::MARK, "Mark this point", key(s, "mark"), Say::Do("mark")));
            if s.has_mark {
                all.push(act(&glyph::TURN_BACK, "Go back to the mark", String::new(), Say::ToMark));
            }
            if s.can_undo {
                all.push(act(&glyph::UNDO, "Undo the rewind", String::new(), Say::Do("undo")));
            }
            if s.private && !now.notes.trim().is_empty() {
                all.push(act(&glyph::NOTES, "My notes", String::new(), Say::ShowNotes));
            }
            all.push(act(&glyph::DELETE, "Delete this take", String::new(), Say::Do("discard")));
        }
        Page::Camera | Page::Microphone => {
            let camera = s.page == Page::Camera;
            all.push(Item::Head(if camera { "Camera" } else { "Microphone" }, Page::Main));
            let now = if camera { &now.camera } else { &now.microphone };
            for (name, id) in devices(s, camera) {
                let on = id == *now;
                let change: Change = Arc::new(move |s| if camera { s.camera = id.clone() } else { s.microphone = id.clone() });
                all.push(Item::Pick(name, on, Say::Set(change, Then::Devices, Page::Main)));
            }
        }
        Page::Quality => {
            all.push(Item::Head("Quality", Page::Main));
            all.extend(picks(QUALITY, shown_id(QUALITY, &now.quality), Page::Main, |s, v| s.quality = v.into()));
        }
        Page::Limit => {
            all.push(Item::Head("Size limit", Page::Main));
            all.extend(picks(LIMIT, now.limit_mb, Page::Main, |s, v| s.limit_mb = v));
        }
        Page::Countdown => {
            all.push(Item::Head("Countdown", Page::Main));
            all.extend(picks(COUNTDOWN, now.countdown, Page::Main, |s, v| s.countdown = v));
        }
        Page::Rewind => {
            all.push(Item::Head("Rewind", Page::Main));
            all.extend(picks(REWIND, now.rewind_seconds, Page::Main, |s, v| s.rewind_seconds = v));
        }
        Page::More => {
            all.push(Item::Head("More", Page::Main));
            all.push(Item::Open("Record", named(RECORD, &now.record), Page::Record));
            if s.screens.len() > 1 {
                all.push(Item::Open("Screen", s.screen.clone(), Page::Screen));
            }
            all.push(Item::Open("Resolution", named(RESOLUTION, &now.resolution), Page::Resolution));
            all.push(Item::Open("Frame rate", shown(RATE, &now.fps), Page::Rate));
            all.push(Item::Open("Planned length", shown(LENGTH, &now.planned_minutes), Page::Length));
            all.push(Item::Do(None, "Notes".into(), String::new(), Say::EditNotes));
            all.push(Item::Open("Earlier takes", String::new(), Page::Takes));
            all.push(Item::Open("Shortcut keys", String::new(), Page::Keys));
        }
        Page::Record => {
            all.push(Item::Head("Record", Page::More));
            for &(name, id) in RECORD.iter().filter(|r| r.1 != "window" || !cfg!(target_os = "macos")) {
                let say = match id {
                    "area" => Say::AreaFirst,
                    "window" if !s.windows.is_empty() => Say::Page(Page::Windows),
                    _ => Say::Set(Arc::new(move |s| s.record = id.into()), Then::Place, Page::More),
                };
                all.push(Item::Pick(name.into(), now.record == id, say));
            }
        }
        Page::Windows => {
            all.push(Item::Head("Which window?", Page::Record));
            all.extend(s.windows.iter().map(|w| Item::Pick(w.name.clone(), false, Say::Window(w.clone()))));
        }
        Page::Screen => {
            all.push(Item::Head("Screen", Page::More));
            for name in &s.screens {
                let id = name.clone();
                all.push(Item::Pick(name.clone(), *name == s.screen,
                    Say::Set(Arc::new(move |s| s.monitor = id.clone()), Then::Place, Page::More)));
            }
        }
        Page::Resolution => {
            all.push(Item::Head("Resolution", Page::More));
            all.extend(picks(RESOLUTION, shown_id(RESOLUTION, &now.resolution), Page::More, |s, v| s.resolution = v.into()));
        }
        Page::Rate => {
            all.push(Item::Head("Frame rate", Page::More));
            all.extend(picks(RATE, now.fps, Page::More, |s, v| s.fps = v));
        }
        Page::Length => {
            all.push(Item::Head("Planned length", Page::More));
            all.extend(picks(LENGTH, now.planned_minutes, Page::More, |s, v| s.planned_minutes = v));
        }
        Page::Takes => {
            all.push(Item::Head("Earlier takes", Page::More));
            if s.takes.is_empty() {
                all.push(Item::Pair("None".into(), String::new()));
            }
            all.extend(s.takes.iter().take(8).map(|take| Item::Do(
                None, crate::when(take.created as i64, "%e %b, %H:%M").trim().to_owned(), send_core::clock(take.seconds),
                Say::Take(take.folder.clone()))));
        }
        Page::Keys => {
            all.push(Item::Head("Shortcut keys", Page::More));
            if !s.keys.is_empty() {
                all.extend(keys::KEYS.iter().map(|k| Item::Pair(k.2.into(), key(s, k.0))));
            } else if s.on_niri {
                all.push(Item::Words("Send adds one small file to your niri settings and makes a backup first.".into()));
                all.push(Item::Do(None, "Turn on the keys".into(), String::new(), Say::NiriKeys));
            } else {
                all.push(Item::Words("Set these commands as keys in your desktop's keyboard settings.".into()));
                all.extend(keys::KEYS.iter().map(|k| Item::Pair(k.2.into(), format!("send {}", k.0))));
            }
        }
        Page::Words(words) => all.push(Item::Say(words.clone())),
    }
    all
}

fn shown_id(all: Choices<&'static str>, now: &str) -> &'static str {
    all.iter().find(|(_, id)| *id == now).map_or("", |(_, id)| id)
}

/// How high the panel is for this page, without its shadow.
pub fn tall(s: &Side) -> f32 {
    items(s).iter().map(Item::high).sum::<f32>() + PAD * 2.0
}

fn label(words: impl Into<String>, style: TextStyle) -> El {
    text(words.into()).font(style).color(look().ink).max_lines(1).grow(1.0).min_w(0.0)
}

fn value(words: String) -> El {
    text(words).font(letters(13.0, 400.0)).color(look().soft).max_lines(1).max_w(150.0)
}

fn press(line: El, s: &Side, say: Say) -> El {
    let (look, out) = (look(), s.out.clone());
    line.role("button").hover_fill(look.lift).press_fill(look.press).on_press(move |_: &mut Side| out(say.clone()))
}

fn line(name: &str) -> El {
    row().key(name.to_owned()).w_full().h(ROW).px(10.0).gap(10.0).radius(8.0).items_center()
}

fn show(s: &Side, item: Item) -> El {
    let look = look();
    match item {
        Item::Head(title, back) => row().key("head").w_full().h(ROW).gap(4.0).items_center()
            .child(press(el().key("back").label("Back").size(30.0, 30.0).radius(15.0).center()
                .child(glyph::plain(&glyph::BACK, 17.0, look.soft)), s, Say::Page(back)))
            .child(label(title, STRONG)),
        Item::Open(name, now, page) => {
            let mut made = line(name).child(label(name, WORDS));
            if name == "Microphone" && now != "Off" {
                made = made.child(voice(if s.settings.muted { 0.0 } else { s.level }));
            }
            press(made.child(value(now)).child(glyph::plain(&glyph::NEXT, 14.0, look.soft)), s, Say::Page(page))
        }
        Item::Do(which, name, end, say) => {
            let mut made = line(&name);
            if let Some(which) = which {
                made = made.child(glyph::plain(which, 18.0, look.ink));
            }
            press(made.child(label(name, WORDS)).child(value(end)), s, say)
        }
        Item::Pick(name, on, say) => {
            let mut made = line(&name).child(label(name, WORDS));
            if on {
                made = made.child(glyph::plain(&glyph::CHECK, 16.0, look.ink));
            }
            press(made, s, say)
        }
        Item::Switch(name, on, say) => press(line(name).child(label(name, WORDS)).child(switch(on)), s, say).role("switch").checked(on),
        Item::Pair(name, end) => line(&name).child(label(name, WORDS)).child(value(end)),
        Item::Words(words) => el().key("words").w_full().px(10.0).py(6.0)
            .child(text(words).font(TextStyle { line_height: 19.0, ..WORDS }).color(look.soft).wrap().w_full()),
        Item::Say(words) => row().key("say").w_full().pl(10.0).gap(6.0).items_start()
            .child(el().w(WIDE - PAD * 2.0 - 50.0).py(8.0)
                .child(text(words).font(TextStyle { line_height: 19.0, ..WORDS }).color(look.ink).wrap().w_full()))
            .child(press(el().key("close").label("Close").size(34.0, 34.0).radius(17.0).center()
                .child(glyph::plain(&glyph::CLOSE, 16.0, look.soft)), s, Say::CloseSide)),
    }
}

/// A small ring that follows the voice.
fn voice(level: f32) -> El {
    let look = look();
    let side = 4.0 + 10.0 * level.clamp(0.0, 1.0).sqrt();
    el().key("voice").size(18.0, 18.0).radius(9.0).border(1.5, look.soft.alpha(0.5)).center()
        .child(el().key("level").size(side, side).radius(side / 2.0).fill(look.ink))
}

fn switch(on: bool) -> El {
    let look = look();
    el().size(36.0, 21.0).radius(10.5).padding(2.5).fill(if on { look.ink } else { look.soft.alpha(0.4) })
        .child(el().key("knob").size(16.0, 16.0).radius(8.0).fill(look.face).offset(if on { 15.0 } else { 0.0 }, 0.0))
}

pub fn side(s: &Side) -> El {
    let rows = col().w_full().children(items(s).into_iter().map(|item| show(s, item)));
    sheet(col().key(format!("{:?}", s.page)).w_full().h_full().hit()
        .child(el().w_full().h_full().padding(PAD).scroll(ScrollSpec::default()).child(rows)), 14.0)
}

pub fn view(s: &Side, _: &mut Cx<Side>) -> El {
    side(s)
}

/// The place to write the notes.
pub struct Writing {
    pub words: rune::TextEdit,
    pub out: Out,
}

pub const WRITING: (f32, f32) = (460.0 + SHADE * 2.0, 320.0 + SHADE * 2.0);

pub fn writing(s: &Writing) -> El {
    let (look, change, close) = (look(), s.out.clone(), s.out.clone());
    sheet(col().w_full().h_full().hit().padding(PAD)
        .child(row().w_full().h(ROW).pl(10.0).items_center().child(label("Notes", STRONG))
            .child(el().key("close").label("Close").role("button").size(34.0, 34.0).radius(17.0).center()
                .hover_fill(look.lift).child(glyph::plain(&glyph::CLOSE, 16.0, look.soft))
                .on_press(move |s: &mut Writing| close(Say::Notes(s.words.text.clone())))))
        .child(rune::text_input(&s.words, TextStyle { line_height: 21.0, ..letters(14.5, 400.0) }).key("words").w_full().grow(1.0)
            .px(10.0).color(look.ink).autofocus()
            .placeholder("What do you want to say?", look.soft)
            .on_edit(|s: &mut Writing| &mut s.words)
            .on_input_change(move |s: &mut Writing, _: &mut rune::Tx| change(Say::Set(notes(s.words.text.clone()), Then::Nothing, Page::More))))
        .child(text("Only you see these. They are not in the video.").font(SMALL).color(look.soft).px(10.0).py(6.0)), 14.0)
}

fn notes(words: String) -> Change {
    Arc::new(move |s| s.notes = words.clone())
}

pub fn writing_view(s: &Writing, _: &mut Cx<Writing>) -> El {
    writing(s)
}

pub fn writing_key(s: &mut Writing, key: &rune::KeyEvent, _: &mut rune::Tx) -> bool {
    let done = key.key == rune::Key::Escape;
    if done {
        (s.out)(Say::Notes(s.words.text.clone()));
    }
    done
}
