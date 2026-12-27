//! The finished video: its picture, its length and size, and what to do with it.

use crate::glyph;
use crate::say::{Out, Say};
use crate::theme::{SHADE, SMALL, STRONG, look, sheet};
use rune::native_surface::{ByteFrame, Format};
use rune::{Color, Cursor, Cx, Drag, El, Icon, Key, KeyEvent, NativeSurface, Phase, SurfaceFit, Tx, col, el, row, text};
use send_engine::{Frame, Saved};
use std::sync::Arc;
use std::thread;

const PICTURE: (f32, f32) = (384.0, 216.0);
const PAD: f32 = 10.0;
const STRIP: f32 = 48.0;
const HANDLE: f32 = 12.0;
const PARTS: usize = 8;
const WIDE: f32 = PICTURE.0 + PAD * 2.0;

type Post = Arc<dyn Fn(Box<dyn FnOnce(&mut Card, &mut Tx) + Send>) + Send + Sync>;

pub struct Card {
    pub saved: Saved,
    picture: NativeSurface,
    strip: Vec<NativeSurface>,
    /// The part to keep, while it is trimmed.
    trim: Option<(f64, f64)>,
    first: bool,
    saving: bool,
    asked: u64,
    pub out: Out,
    /// Changes this card from another thread.
    pub post: Post,
}

pub fn size(trim: bool) -> (f32, f32) {
    let more = if trim { STRIP + PAD } else { 0.0 };
    (WIDE + SHADE * 2.0, PICTURE.1 + 44.0 + PAD * 3.0 + more + SHADE * 2.0)
}

/// Rune wants rows without a gap at the end.
pub fn bytes(frame: Frame) -> ByteFrame {
    let row = frame.width as usize * 4;
    let data = if frame.stride == row { frame.data } else {
        frame.data.chunks(frame.stride).take(frame.height as usize).flat_map(|r| &r[..row]).copied().collect()
    };
    ByteFrame::new(frame.width, frame.height, Format::Bgrx, Default::default(), [data, Vec::new()])
}

impl Card {
    pub fn new(saved: Saved, out: Out, post: Post) -> Card {
        let mut made = Card { saved, picture: NativeSurface::new(), strip: Vec::new(), trim: None, first: true, saving: false, asked: 0, out, post };
        made.show_at(0.0);
        made
    }

    /// Read a picture of the video on a worker, then show it.
    fn show_at(&mut self, at: f64) {
        self.asked += 1;
        let (path, post, round) = (self.saved.path.clone(), self.post.clone(), self.asked);
        thread::spawn(move || if let Some(frame) = send_engine::still(&path, at, 480) {
            post(Box::new(move |card, _| if card.asked == round {
                let _ = card.picture.push_bytes(bytes(frame), round);
            }));
        });
    }

    fn start_trim(&mut self) {
        self.trim = Some((0.0, 1.0));
        self.strip = (0..PARTS).map(|_| NativeSurface::new()).collect();
        for (n, part) in self.strip.iter().enumerate() {
            let (path, part, post) = (self.saved.path.clone(), part.clone(), self.post.clone());
            let at = self.saved.seconds * (n as f64 + 0.5) / PARTS as f64;
            thread::spawn(move || if let Some(frame) = send_engine::still(&path, at, 96) {
                let _ = part.push_bytes(bytes(frame), 1);
                post(Box::new(|_, _| {}));
            });
        }
        (self.out)(Say::CardSize(true));
    }

    fn cancel_trim(&mut self) {
        (self.trim, self.saving) = (None, false);
        self.show_at(0.0);
        (self.out)(Say::CardSize(false));
    }

    fn dragged(&mut self, d: &mut Drag) {
        let Some((from, to)) = self.trim else { return };
        let part = |x: f32| (x / PICTURE.0) as f64;
        let at = part(d.start_x + d.dx).clamp(0.0, 1.0);
        if d.phase == Phase::Down {
            self.first = (part(d.start_x) - from).abs() < (part(d.start_x) - to).abs();
            return;
        }
        let least = (0.5 / self.saved.seconds).min(1.0);
        let (from, to) = if self.first { (at.min(to - least).max(0.0), to) } else { (from, at.max(from + least).min(1.0)) };
        self.trim = Some((from, to));
        self.show_at(self.saved.seconds * if self.first { from } else { (to - 0.001).max(0.0) });
    }
}

pub fn key(s: &mut Card, key: &KeyEvent, _: &mut Tx) -> bool {
    if key.key != Key::Escape {
        return false;
    }
    if s.trim.is_some() { s.cancel_trim() } else { (s.out)(Say::CardClosed { again: false }) }
    true
}

fn tool(name: &'static str, which: &'static Icon, act: impl Fn(&mut Card, &mut Tx) + 'static) -> El {
    let look = look();
    el().key(name).label(name).help(name).role("button").size(40.0, 40.0).radius(20.0).center().hover_fill(look.lift).press_fill(look.press)
        .child(glyph::plain(which, 19.0, look.ink)).on_press(act)
}

fn main_button(name: &'static str, on: bool, act: impl Fn(&mut Card, &mut Tx) + 'static) -> El {
    let look = look();
    let made = el().key(name).role("button").h(36.0).px(18.0).radius(18.0).center().fill(look.ink).ml(6.0)
        .child(text(name).font(STRONG).color(look.face)).disabled(!on).opacity(if on { 1.0 } else { 0.5 });
    if on { made.hover_fill(look.ink.alpha(0.88)).press_scale(0.97).on_press(act) } else { made }
}

pub fn card(s: &Card) -> El {
    let look = look();
    let close = s.out.clone();
    let top = el().key("picture").size(PICTURE.0, PICTURE.1).radius(8.0).fill(look.lift)
        .child(el().w_full().h_full().radius(8.0).native_surface(&s.picture, SurfaceFit::Fill))
        .child(el().key("close").label("Close").role("button").pin(None, Some(8.0), Some(8.0), None).size(32.0, 32.0).radius(16.0)
            .center().fill(Color::srgb(0x121214).alpha(0.62)).hover_fill(Color::srgb(0x121214).alpha(0.85))
            .child(glyph::plain(&glyph::CLOSE, 16.0, Color::WHITE))
            .on_press(move |_: &mut Card| close(Say::CardClosed { again: false })));
    let line = row().w_full().h(44.0).pl(4.0).gap(2.0).items_center();
    let foot = match s.trim {
        None => {
            let size = s.saved.bytes as f64 / 1e6;
            let size = if size < 10.0 { format!("{size:.1} MB") } else { format!("{size:.0} MB") };
            let again = s.out.clone();
            line.child(col().grow(1.0).min_w(0.0)
                    .child(text(send_core::clock(s.saved.seconds)).font(STRONG).color(look.ink))
                    .child(text(size).font(SMALL).color(look.soft)))
                .child(tool("Show in folder", &glyph::FOLDER, |s, tx| { let _ = tx.reveal_path(&s.saved.path); }))
                .child(tool("Trim", &glyph::TRIM, |s, _| s.start_trim()))
                .child(el().key("again").label("Record again").help("Record again").role("button").size(40.0, 40.0).radius(20.0).center()
                    .hover_fill(look.lift).press_fill(look.press).child(glyph::record(false))
                    .on_press(move |_: &mut Card| again(Say::CardClosed { again: true })))
                .child(main_button("Play", true, |s, tx| if tx.open_path(&s.saved.path).is_err() {
                    let _ = tx.reveal_path(&s.saved.path);
                }))
        }
        Some((from, to)) => line
            .child(text(send_core::clock((to - from) * s.saved.seconds)).font(STRONG).color(look.ink).grow(1.0))
            .child(tool("Cancel", &glyph::CLOSE, |s, _| s.cancel_trim()))
            .child(main_button("Save", !s.saving, move |s, _| {
                s.saving = true;
                (s.out)(Say::Trim(s.saved.take.clone(), from * s.saved.seconds, to * s.saved.seconds));
            })),
    };
    let mut all = col().w_full().h_full().hit().padding(PAD).gap(PAD).child(top);
    if let Some(ends) = s.trim {
        all = all.child(strip(s, ends));
    }
    sheet(all.child(foot), 16.0)
}

fn strip(s: &Card, (from, to): (f64, f64)) -> El {
    let look = look();
    let (wide, from, to) = (PICTURE.0, from as f32 * PICTURE.0, to as f32 * PICTURE.0);
    let gone = Color::srgb(0x121214).alpha(0.62);
    let part = |key: &'static str, x: f32, w: f32| el().key(key).pin(Some(x), Some(0.0), None, None).size(w, STRIP);
    let grip = |key, x| part(key, x, HANDLE).fill(look.ink).center().child(el().size(2.0, 14.0).radius(1.0).fill(look.face));
    el().key("strip").size(wide, STRIP).clip_rounded(8.0).hit().cursor(Cursor::ResizeEw).fill(look.lift)
        .children(s.strip.iter().enumerate().map(|(n, one)| {
            el().key(format!("p{n}")).pin(Some(wide / PARTS as f32 * n as f32), Some(0.0), None, None).size(wide / PARTS as f32, STRIP)
                .native_surface(one, SurfaceFit::Fill)
        }))
        .child(part("before", 0.0, from).fill(gone)).child(part("after", to, wide - to).fill(gone))
        .child(part("kept", from, to - from).border(2.0, look.ink))
        .child(grip("from", from)).child(grip("to", to - HANDLE))
        .on_drag(|s: &mut Card, d, _| s.dragged(d))
}

pub fn view(s: &Card, _: &mut Cx<Card>) -> El {
    card(s)
}

/// For the review pictures.
pub fn sample(saved: Saved, picture: Frame, out: Out) -> Card {
    let made = Card { saved, picture: NativeSurface::new(), strip: Vec::new(), trim: None, first: true, saving: false, asked: 0, out, post: Arc::new(|_| {}) };
    let _ = made.picture.push_bytes(bytes(picture), 1);
    made
}

