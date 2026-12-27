//! Draws one part of Send as a picture, without a desktop:
//! SHOT=ready SEND_THEME=dark pictures --snap ready.png --size 420x420 --scale 2

use rune::{App, AppSpec, Color, Cx, El, Live, NativeSurface, el};
use send_app::app::State;
use send_app::bar::{self, Bar, Count, Hands, Tip};
use send_app::card::{self, Card};
use send_app::face::{self, Stage};
use send_app::options::{self, Page, Side};
use send_app::say::Out;
use send_app::theme::SHADE;
use send_core::Settings;
use send_engine::{Device, Frame, Saved};
use std::env;
use std::sync::Arc;

struct Shot {
    name: String,
    bar: Bar,
    tip: Tip,
    side: Side,
    count: Count,
    hands: Hands,
    stage: Stage,
    card: Card,
}

/// A soft picture instead of a person or a screen.
fn drawing(w: u32, h: u32) -> Frame {
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            data.extend([(150.0 + 70.0 * v) as u8, (130.0 + 60.0 * u) as u8, (110.0 + 80.0 * (1.0 - v)) as u8, 255]);
        }
    }
    Frame { width: w, height: h, stride: w as usize * 4, data }
}

fn make() -> Shot {
    let name = env::var("SHOT").unwrap_or_else(|_| "ready".into());
    let out: Out = Arc::new(|_| {});
    let going = matches!(name.as_str(), "recording" | "faded" | "now");
    let state = if going { State::Recording } else { State::Ready };
    let mut settings = Settings { folder: "/home/me/Videos/Send".into(), notes: "Hello".into(), ..Settings::default() };
    let device = |id: &str, name: &str| Device { id: id.into(), name: name.into() };
    let page = match name.as_str() {
        "now" => Page::Now, "more" => Page::More, "keys" | "nokeys" => Page::Keys, "camera" => Page::Camera,
        "words" => Page::Words("The camera stopped. The recording goes on without your face.".into()), _ => Page::Main,
    };
    let keys = [("go", "S"), ("rewind", "Z"), ("retry", "R"), ("toggle", "P"), ("mark", "X"), ("mute", "A")];
    let frames = NativeSurface::new();
    let _ = frames.push_bytes(card::bytes(drawing(480, 480)), 1);
    settings.face.corner = None;
    (settings.face.x, settings.face.y) = (0.5, 0.35);
    let mut stage = Stage::new(frames, &settings, (420.0, 420.0), out.clone());
    stage.seen = true;
    let saved = Saved { path: "/nothing.mp4".into(), seconds: 187.0, bytes: 41_300_000, take: "/nothing".into() };
    Shot {
        bar: Bar {
            state, has_take: false, rewind: 5, time: "1:24".into(), breath: 1.0, near: false, over: false,
            strength: if name == "faded" { 0.4 } else { 1.0 }, held: false, out: out.clone(),
        },
        tip: Tip { name: "Rewind".into(), key: Some("Super+Alt+Z".into()), left: false },
        side: Side {
            page, state, cameras: vec![device("a", "Integrated Camera")], microphones: vec![device("b", "Built-in Microphone")],
            windows: vec![], screens: vec!["eDP-1".into()], screen: "eDP-1".into(), takes: vec![],
            keys: if name == "nokeys" { vec![] } else { keys.map(|(n, k)| (n, format!("Super+Alt+{k}"))).into() }, on_niri: true, has_mark: true, can_undo: true, private: true,
            level: 0.35, settings: settings.clone(), out: out.clone(),
        },
        count: Count { number: 3, seconds: 1.0, left: Live::new([0.0, 0.7]) },
        hands: Hands { face: settings.face.clone(), out: out.clone() },
        card: card::sample(saved, drawing(960, 540), out),
        stage, name,
    }
}

fn view(s: &Shot, cx: &mut Cx<Shot>) -> El {
    send_app::theme::seen(cx.system_dark(), false);
    let dark = send_app::theme::dark();
    let (w, h) = cx.window_size();
    let put = |child: El, x: f32, y: f32, w: f32, h: f32| el().pin(Some(x), Some(y), None, None).size(w, h).child(child);
    let desk = el().w_full().h_full().fill(if dark { Color::srgb(0x3a4149) } else { Color::srgb(0xc9d3dc) });
    let top = (h - bar::TALL) / 2.0;
    let left = w - 10.0 - bar::WIDE;
    let pill = put(bar::bar(&s.bar), left - SHADE, top - SHADE - bar::TIMER, bar::WIDE + SHADE * 2.0, bar::TALL + bar::TIMER + SHADE * 2.0);
    match s.name.as_str() {
        "ready" | "recording" | "faded" => desk.child(pill),
        // The buttons only answer inside the app, so the light spot of the pointer is drawn here.
        "tip" => desk.child(pill)
            .child(put(el().size(40.0, 40.0).radius(20.0).fill(send_app::theme::look().lift), left + 4.0, top + bar::middle(1) - 20.0, 40.0, 40.0))
            .child(put(bar::tip(&s.tip), left - 10.0 - bar::TIP.0, top + bar::middle(1) - 16.0, bar::TIP.0, bar::TIP.1)),
        "notes" => desk.child(put(bar::notes(&bar::Notes { words: "Say hello.\nShow the list, then open one item and explain what each part of it does.\nThank them.".into() }),
            -12.0, 0.0, bar::NOTES + SHADE * 2.0, 160.0)),
        "count" => desk.child(put(bar::count(&s.count), (w - bar::COUNT) / 2.0, (h - bar::COUNT) / 2.0, bar::COUNT, bar::COUNT)),
        "face" => {
            let (x, y) = s.stage.place();
            let size = s.stage.face.size as f32;
            let (wide, tall) = bar::HANDS;
            desk.child(put(face::stage(&s.stage), 0.0, 0.0, w, h))
                .child(put(bar::hands(&s.hands), x as f32 + (size - wide) / 2.0 - SHADE, y as f32 + size + 8.0 - SHADE, wide + SHADE * 2.0, tall + SHADE * 2.0))
        }
        "card" => {
            let (wide, tall) = card::size(false);
            desk.child(put(card::card(&s.card), (w - wide) / 2.0, (h - tall) / 2.0, wide, tall))
        }
        _ => {
            let tall = options::tall(&s.side);
            let middle = top + if s.name == "words" { bar::middle(0) } else { bar::middle(bar::GEAR) };
            let y = (middle - tall / 2.0).clamp(10.0, h - 10.0 - tall);
            desk.child(pill).child(put(options::side(&s.side), left - 14.0 - options::WIDE - SHADE, y - SHADE, options::WIDE + SHADE * 2.0, tall + SHADE * 2.0))
        }
    }
}

fn main() {
    App::new(AppSpec::new("Send", (420.0, 420.0), make, view)).srgb_blend(true).run();
}
