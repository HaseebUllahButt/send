//! Draw a box around the part of the screen to record.

use crate::say::{Out, Say};
use crate::theme::letters;
use rune::{Color, Cursor, Cx, Drag, El, Key, KeyEvent, Phase, Tx, el, text};

pub struct Area {
    pub screen: (f32, f32),
    pub drawn: Option<[f32; 4]>,
    pub out: Out,
}

fn drag(s: &mut Area, d: &mut Drag, _: &mut Tx) {
    let ((w, h), (x, y)) = (s.screen, (d.start_x, d.start_y));
    if d.phase == Phase::Move {
        s.drawn = Some([x.min(x + d.dx).max(0.0), y.min(y + d.dy).max(0.0), x.max(x + d.dx).min(w), y.max(y + d.dy).min(h)]);
    } else if d.phase != Phase::Down {
        match s.drawn {
            Some([l, t, r, b]) if r - l >= 160.0 && b - t >= 120.0 =>
                (s.out)(Say::Area(Some([l / w, t / h, r / w, b / h].map(f64::from)))),
            _ => s.drawn = None, // too small to be meant
        }
    }
}

pub fn key(s: &mut Area, key: &KeyEvent, _: &mut Tx) -> bool {
    let cancel = key.key == Key::Escape;
    if cancel {
        (s.out)(Say::Area(None));
    }
    cancel
}

pub fn view(s: &Area, _: &mut Cx<Area>) -> El {
    let shade = Color::srgb(0x121214).alpha(0.5);
    let whole = el().key("sheet").w_full().h_full().hit().cursor(Cursor::Crosshair).on_drag(drag);
    let piece = |key: &'static str, l: f32, t: f32, w: f32, h: f32| el().key(key).pin(Some(l), Some(t), None, None).size(w, h);
    let (w, h) = s.screen;
    let note = |words: String| el().h(38.0).px(16.0).radius(10.0).fill(Color::srgb(0x17171b).alpha(0.92)).center()
        .child(text(words).font(letters(14.0, 500.0)).color(Color::WHITE).max_lines(1));
    match s.drawn {
        None => whole.fill(shade).center().child(note("Drag a box around the part to record. Press Esc to cancel.".into())),
        Some([l, t, r, b]) => whole
            .child(piece("top", 0.0, 0.0, w, t).fill(shade)).child(piece("bottom", 0.0, b, w, h - b).fill(shade))
            .child(piece("left", 0.0, t, l, b - t).fill(shade)).child(piece("right", r, t, w - r, b - t).fill(shade))
            .child(piece("box", l, t, r - l, b - t).border(1.5, Color::WHITE).center()
                .child(note(format!("{:.0} × {:.0}", r - l, b - t)))),
    }
}
