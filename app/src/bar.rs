//! The slim bar, its names, the countdown and the notes: everything that no video should show.

use crate::app::State;
use crate::glyph;
use crate::say::{Out, Say};
use crate::theme::{self, SHADE, letters, look, sheet};
use rune::{Cx, Curve, Easing, El, Live, Shape, TextStyle, canvas, col, el, row, text};

pub const WIDE: f32 = 48.0;
const TOOL: f32 = 40.0;
const GAP: f32 = 2.0;
const PAD: f32 = 4.0;
const APART: f32 = 8.0;
/// The timer sits on top of the buttons, so they stay where they are when it comes.
pub const TIMER: f32 = 26.0;
pub const TALL: f32 = PAD * 2.0 + TOOL * 6.0 + GAP * 5.0 + APART;
pub const GEAR: usize = 4;

/// The middle of a button, from the top of the pill without the timer.
pub fn middle(index: usize) -> f32 {
    PAD + (TOOL + GAP) * index as f32 + TOOL / 2.0 + if index >= GEAR { APART } else { 0.0 }
}

pub struct Bar {
    pub state: State,
    pub has_take: bool,
    pub rewind: u32,
    pub time: String,
    /// Waiting for the desktop to give its screen: the red dot breathes, 0 to 1.
    pub breath: f32,
    pub near: bool,
    pub over: bool,
    /// How well it can be seen while nobody needs it.
    pub strength: f32,
    pub held: bool,
    pub out: Out,
}

pub const NAMES: [(&str, &str); 6] = [
    ("Record", "go"), ("Rewind", "rewind"), ("Retry", "retry"), ("Pause", "toggle"), ("Settings", ""), ("Close", "")];

/// The name of a button right now, and its shortcut command.
pub fn name(index: usize, state: State) -> (&'static str, &'static str) {
    match (index, state) {
        (0, State::Ready) => NAMES[0],
        (0, _) => ("Stop", "go"),
        (3, State::Paused) => ("Continue", "toggle"),
        _ => NAMES[index],
    }
}

fn button(s: &Bar, index: usize, picture: El, on: bool, say: Say) -> El {
    let look = look();
    let (hover, drag, press) = (s.out.clone(), s.out.clone(), s.out.clone());
    let made = el().key(NAMES[index].0).label(name(index, s.state).0).role("button").size(TOOL, TOOL)
        .radius(TOOL / 2.0).center()
        .on_hover_change(move |_: &mut Bar, over, _| hover(Say::Tip(over.then_some(index))))
        .on_drag(move |_: &mut Bar, d, _| drag(Say::Drag(d.phase, d.dx, d.dy)))
        .child(picture.opacity(if on { 1.0 } else { 0.32 }));
    if !on {
        return made;
    }
    made.hover_fill(look.lift).press_fill(look.press).press_scale(0.94)
        .on_press(move |_: &mut Bar| press(say.clone()))
}

pub fn bar(s: &Bar) -> El {
    let look = look();
    let going = matches!(s.state, State::Recording | State::Paused);
    // During a countdown, another press goes further back.
    let back = going || (s.state == State::Starting && s.has_take);
    let timed = s.state != State::Ready;
    let line = |which| glyph::plain(which, 20.0, look.ink);
    let quiet = |which| glyph::plain(which, 17.0, look.soft);
    let (inside, drag) = (s.out.clone(), s.out.clone());
    let time = el().key("time").w_full().h(if timed { TIMER } else { 0.0 }).center().pt(if timed { 6.0 } else { 0.0 })
        .opacity(if timed { 1.0 } else { 0.0 })
        .child(text(s.time.clone()).font(TextStyle { features: "'tnum' 1", ..letters(if s.time.len() > 5 { 10.5 } else { 12.5 }, 600.0) })
            .color(if s.over { look.red } else if s.near { look.near } else { look.ink }));
    let tools = col().w_full().padding(PAD).gap(GAP).items_center()
        .child(button(s, 0, glyph::record(timed).opacity(s.breath), s.state != State::Saving, Say::Record))
        .child(button(s, 1, glyph::rewind(s.rewind), back, Say::Do("rewind")))
        .child(button(s, 2, line(&glyph::RETRY), back, Say::Do("retry")))
        .child(button(s, 3, line(if s.state == State::Paused { &glyph::PLAY } else { &glyph::PAUSE }), going, Say::Do("toggle")))
        .child(button(s, GEAR, quiet(&glyph::SETTINGS), true, Say::Gear).mt(APART))
        .child(button(s, 5, quiet(&glyph::CLOSE), s.state == State::Ready, Say::Close));
    let pill = col().key("pill").w_full().h(TALL + if timed { TIMER } else { 0.0 }).hit()
        .cursor(if s.held { rune::Cursor::Grabbing } else { rune::Cursor::Default })
        .on_hover_change(move |_: &mut Bar, over, _| inside(Say::Inside(over)))
        .on_drag(move |_: &mut Bar, d, _| drag(Say::Drag(d.phase, d.dx, d.dy)))
        .child(time).child(tools);
    // It grows upward, so it hangs from the bottom of its window.
    col().w_full().h_full().justify_end()
        .child(el().w_full().h(TALL + SHADE * 2.0 + if timed { TIMER } else { 0.0 })
            .opacity(s.strength).opacity_motion(Curve::ease_in_out(0.25)).child(sheet(pill, WIDE / 2.0)))
}

pub fn view(s: &Bar, _: &mut Cx<Bar>) -> El {
    bar(s)
}

/// A name and its key, beside a button.
pub struct Tip {
    pub name: String,
    pub key: Option<String>,
    pub left: bool,
}

pub const TIP: (f32, f32) = (240.0, 32.0);

pub fn tip(s: &Tip) -> El {
    let look = look();
    let mut line = row().h_full().px(11.0).gap(10.0).items_center().fill(look.face).radius(9.0).border(1.0, look.hair)
        .child(text(s.name.clone()).font(letters(12.5, 500.0)).color(look.ink));
    if let Some(key) = &s.key {
        line = line.child(text(key.clone()).font(letters(11.5, 400.0)).color(look.soft));
    }
    let place = row().w_full().h_full();
    (if s.left { place.justify_start() } else { place.justify_end() }).child(line)
}

pub fn tip_view(s: &Tip, _: &mut Cx<Tip>) -> El {
    tip(s)
}

/// 3, 2, 1, with one ring that runs out.
pub struct Count {
    pub number: u32,
    /// How long the whole count takes.
    pub seconds: f64,
    pub left: Live<[f32; 2]>,
}

pub const COUNT: f32 = 200.0;

pub fn count(s: &Count) -> El {
    let (white, ink) = (rune::Color::WHITE, rune::Color::srgb(0x17171b));
    let middle = COUNT / 2.0;
    let ring = |color| {
        let points: Vec<[f32; 2]> = (0..=60).map(|n| {
            let turn = n as f32 / 60.0 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            [middle + 82.0 * turn.cos(), middle + 82.0 * turn.sin()]
        }).collect();
        Shape::new().stroke(points, 3.0, color)
    };
    let mut made = el().w_full().h_full().center()
        .child(el().size(184.0, 184.0).radius(92.0).fill(ink.alpha(0.86)).pin(Some(8.0), Some(8.0), None, None))
        .child(el().size(167.0, 167.0).radius(83.5).border(3.0, white.alpha(0.16)).pin(Some(16.5), Some(16.5), None, None));
    if theme::moves() {
        made = made.child(canvas(ring(white)).key("ring").size(COUNT, COUNT).pin(Some(0.0), Some(0.0), None, None)
            .live_trim(s.left.smooth_with(Curve::tween(s.seconds as f32, Easing::LINEAR))));
    }
    made.child(text(s.number.to_string()).key("number").font(letters(88.0, 500.0)).color(white))
}

pub fn count_view(s: &Count, _: &mut Cx<Count>) -> El {
    count(s)
}

/// The owner's notes while they talk.
pub struct Notes {
    pub words: String,
}

pub const NOTES: f32 = 420.0;

/// How high these words are in a box this wide, with room to spare. Whole words go to the next line.
pub fn high(words: &str, wide: f32, size: f32) -> f32 {
    let fit = (wide / (size * 0.54)).max(1.0) as usize;
    let mut lines = 0;
    for line in words.lines() {
        let mut used = 0;
        lines += 1;
        for word in line.split(' ').map(|w| w.chars().count()) {
            if used > 0 && used + 1 + word > fit {
                (lines, used) = (lines + 1, 0);
            }
            used += word + usize::from(used > 0);
            lines += used.saturating_sub(1) / fit;
            used = if used > fit { used % fit } else { used };
        }
    }
    lines.max(1) as f32 * size * 1.45
}

pub fn notes(s: &Notes) -> El {
    let look = look();
    sheet(col().w_full().h_full().px(18.0).py(14.0)
        .child(text(s.words.clone()).font(TextStyle { line_height: 22.0, ..letters(15.0, 400.0) }).color(look.ink).wrap().w_full()), 14.0)
}

pub fn notes_view(s: &Notes, _: &mut Cx<Notes>) -> El {
    notes(s)
}

/// The three small buttons under the face.
pub struct Hands {
    pub face: send_core::settings::Face,
    pub out: Out,
}

pub const HANDS: (f32, f32) = (40.0 * 3.0 + 4.0 + 8.0, 48.0);

pub fn hands(s: &Hands) -> El {
    let look = look();
    let act = |key: &'static str, name: &'static str, which, what: fn(&mut send_core::settings::Face)| {
        let (out, face) = (s.out.clone(), s.face.clone());
        el().key(key).label(name).role("button").size(TOOL, TOOL).radius(TOOL / 2.0).center().hover_fill(look.lift)
            .press_fill(look.press).child(glyph::plain(which, 18.0, look.ink))
            .on_press(move |s: &mut Hands| {
                let mut face = face.clone();
                what(&mut face);
                s.face = face.clone();
                out(Say::FaceButton(Box::new(face)));
            })
    };
    let out = s.out.clone();
    sheet(row().w_full().h_full().px(PAD).gap(GAP).items_center().hit()
        .on_hover_change(move |_: &mut Hands, over, _| out(Say::FaceHover(over)))
        .child(act("shape", "Change the shape", &glyph::SOFT, |f| {
            f.shape = match f.shape.as_str() { "circle" => "rounded", "rounded" => "square", _ => "circle" }.into();
        }))
        .child(act("mirror", "Mirror", &glyph::MIRROR, |f| f.mirror = !f.mirror))
        .child(act("hide", "Hide my face", &glyph::CLOSE, |f| f.visible = false)), HANDS.1 / 2.0)
}

pub fn hands_view(s: &Hands, _: &mut Cx<Hands>) -> El {
    hands(s)
}

