//! Colours, letters and the few shapes that every part uses. Dark and light follow the desktop.

use rune::{Color, El, Shadow, TextStyle, el};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// Clear space around every window part, for its shadow.
pub const SHADE: f32 = 18.0;

pub struct Look {
    pub face: Color,
    pub ink: Color,
    pub soft: Color,
    pub hair: Color,
    pub lift: Color,
    pub press: Color,
    pub shade: Color,
    pub near: Color,
    pub red: Color,
}

static DARK: AtomicBool = AtomicBool::new(true);
static CALM: AtomicBool = AtomicBool::new(false);

/// The desktop's own choice, seen by a window. SEND_THEME wins. True when it changed.
pub fn seen(dark: bool, calm: bool) -> bool {
    static SET: OnceLock<Option<bool>> = OnceLock::new();
    let set = SET.get_or_init(|| match std::env::var("SEND_THEME").as_deref() {
        Ok("dark") => Some(true),
        Ok("light") => Some(false),
        _ => None,
    });
    let dark = set.unwrap_or(dark);
    CALM.store(calm, Ordering::Relaxed);
    DARK.swap(dark, Ordering::Relaxed) != dark
}

pub fn dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

/// False when the desktop asks for less movement.
pub fn moves() -> bool {
    !CALM.load(Ordering::Relaxed)
}

pub fn look() -> Look {
    let c = Color::srgb;
    if dark() {
        Look {
            face: c(0x232428), ink: c(0xf3f3f5), soft: c(0xa9acb4), hair: Color::WHITE.alpha(0.1),
            lift: Color::WHITE.alpha(0.09), press: Color::WHITE.alpha(0.16), shade: Color::BLACK.alpha(0.42),
            near: c(0xffb224), red: c(0xe5484d),
        }
    } else {
        Look {
            face: c(0xfcfcfd), ink: c(0x1c1d20), soft: c(0x5f636b), hair: Color::BLACK.alpha(0.09),
            lift: Color::BLACK.alpha(0.06), press: Color::BLACK.alpha(0.12), shade: Color::BLACK.alpha(0.18),
            near: c(0xa35200), red: c(0xd93d42),
        }
    }
}

pub const fn letters(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}

pub const WORDS: TextStyle = letters(13.5, 400.0);
pub const STRONG: TextStyle = letters(13.5, 600.0);
pub const SMALL: TextStyle = letters(12.0, 400.0);

/// The one surface: the pill, a panel or a card, with its soft shadow.
pub fn sheet(child: El, radius: f32) -> El {
    let look = look();
    el().w_full().h_full().padding(SHADE).child(
        child.fill(look.face).radius(radius).border(1.0, look.hair)
            .box_shadow(Shadow { x: 0.0, y: 3.0, blur: 14.0, spread: 0.0, color: look.shade, inset: false }))
}
