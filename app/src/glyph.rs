//! Every picture on a button. One set (Lucide, ISC licence) on a 24 unit grid, one line weight.

use crate::theme::{self, look};
use rune::{Color, El, Icon, el, icon, text};

macro_rules! line {
    ($($name:ident $path:literal;)*) => {
        $(pub static $name: Icon = Icon {
            name: concat!("send-", stringify!($name)),
            view: 24.0,
            body: concat!("<path d=\"", $path, "\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.7\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"),
        };)*
    };
}

line! {
    MIC "M12 19v3M19 10v2a7 7 0 0 1-14 0v-2M12 2a3 3 0 0 1 3 3v7a3 3 0 0 1-6 0V5a3 3 0 0 1 3-3z";
    MIC_OFF "M12 19v3M15 9.34V5a3 3 0 0 0-5.68-1.33M16.95 16.95A7 7 0 0 1 5 12v-2M18.89 13.23A7 7 0 0 0 19 12v-2M2 2l20 20M9 9v3a3 3 0 0 0 5.12 2.12";
    SETTINGS "M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915M15 12a3 3 0 0 1-6 0a3 3 0 0 1 6 0z";
    CLOSE "M18 6 6 18M6 6l12 12";
    PAUSE "M8.5 5v14M15.5 5v14";
    PLAY "M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z";
    RETRY "M17.971 4.285A2 2 0 0 1 21 6v12a2 2 0 0 1-3.029 1.715l-9.997-5.998a2 2 0 0 1-.003-3.432zM3 20V4";
    TURN_BACK "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5";
    NEXT "m9 18 6-6-6-6";
    BACK "m15 18-6-6 6-6";
    CHECK "M20 6 9 17l-5-5";
    TRIM "M9 6a3 3 0 0 1-6 0a3 3 0 0 1 6 0zM8.12 8.12 12 12M20 4 8.12 15.88M9 18a3 3 0 0 1-6 0a3 3 0 0 1 6 0zM14.8 14.8 20 20";
    FOLDER "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z";
    UNDO "M9 14 4 9l5-5M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5 5.5 5.5 0 0 1-5.5 5.5H11";
    MARK "M17 3a2 2 0 0 1 2 2v15a1 1 0 0 1-1.496.868l-4.512-2.578a2 2 0 0 0-1.984 0l-4.512 2.578A1 1 0 0 1 5 20V5a2 2 0 0 1 2-2z";
    DELETE "M10 11v6M14 11v6M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M3 6h18M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2";
    MIRROR "M12 20v2M12 14v2M12 8v2M12 2v2M8 7l-5.3 9.3A.5.5 0 0 0 3.1 17H8zM16 7l5.3 9.3a.5.5 0 0 1-.4.7H16z";
    NOTES "M21 9a2.4 2.4 0 0 0-.706-1.706l-3.588-3.588A2.4 2.4 0 0 0 15 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2zM15 3v5a1 1 0 0 0 1 1h5";
    SOFT "M8 3h8a5 5 0 0 1 5 5v8a5 5 0 0 1-5 5H8a5 5 0 0 1-5-5V8a5 5 0 0 1 5-5z";
}

pub fn plain(which: &'static Icon, size: f32, color: Color) -> El {
    icon(which, size).color(color)
}

/// The curved arrow with the number of seconds inside.
pub fn rewind(seconds: u32) -> El {
    let ink = look().ink;
    el().size(24.0, 24.0).center().child(icon(&TURN_BACK, 23.0).color(ink).pin(Some(0.5), Some(0.5), None, None))
        .child(text(seconds.to_string()).font(theme::letters(if seconds > 9 { 7.5 } else { 8.5 }, 700.0)).color(ink)
            .offset(0.3, 0.6))
}

/// A ring with a red dot. The dot becomes a square while it records.
pub fn record(on: bool) -> El {
    let look = look();
    let (side, corner) = if on { (10.0, 3.0) } else { (16.0, 8.0) };
    el().size(24.0, 24.0).radius(12.0).border(1.7, look.ink).center()
        .child(el().key("dot").size(side, side).radius(corner).fill(look.red))
}
