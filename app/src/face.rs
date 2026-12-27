//! Your face on the screen. One clear sheet covers the screen and never moves, so a drag is smooth.
//! Only the face takes the pointer. Everything else goes to the apps below.

use crate::say::{Out, Say};
use crate::theme::{self, look};
use rune::{Color, Cursor, Cx, Drag, El, Live, NativeSurface, Phase, PointerEvent, Shadow, Spring, SurfaceFit, Tx, el};
use send_core::settings::{Face as Place, Settings};
use send_engine::DrawnFace;

const GRIP: f32 = 12.0;

/// The part of the screen the face may use: the recorded area, or all of it.
pub fn room(settings: &Settings) -> [f64; 4] {
    settings.area.filter(|_| settings.record == "area").unwrap_or([0.0, 0.0, 1.0, 1.0])
}

pub fn radius(shape: &str, size: f64) -> f64 {
    match shape { "circle" => size / 2.0, "rounded" => size * 0.18, _ => 0.0 }
}

/// The face for a recording of one window, where the one on the screen is not in the picture.
pub fn drawn(face: &Place, size: (u32, u32), scale: f64) -> DrawnFace {
    let (w, h) = (size.0 as f64, size.1 as f64);
    let scale = scale * (h / 700.0).min(1.0);
    let side = (face.size * scale).min(w.min(h));
    let (x, y) = face.place(w, h, scale, [0.0, 0.0, 1.0, 1.0]);
    DrawnFace { x: x as i32, y: y as i32, size: side as u32 / 2 * 2, radius: radius(&face.shape, side), mirror: face.mirror }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hand {
    Away,
    Move,
    Size,
}

pub struct Stage {
    pub frames: NativeSurface,
    /// There is a picture of the camera.
    pub seen: bool,
    pub face: Place,
    pub room: [f64; 4],
    /// Show where the recorded area ends.
    pub area: bool,
    pub screen: (f64, f64),
    at: Live<[f32; 2]>,
    hand: Hand,
    edge: bool,
    held: (f64, f64, f64),
    pub out: Out,
}

impl Stage {
    pub fn new(frames: NativeSurface, settings: &Settings, screen: (f64, f64), out: Out) -> Stage {
        let mut made = Stage {
            frames, seen: false, face: settings.face.clone(), room: room(settings), area: settings.record == "area", screen,
            at: Live::new([0.0, 0.0]), hand: Hand::Away, edge: false, held: (0.0, 0.0, 0.0), out,
        };
        made.settle(false);
        made
    }

    pub fn place(&self) -> (f64, f64) {
        self.face.place(self.screen.0, self.screen.1, 1.0, self.room)
    }

    /// Go to the right place, with a short movement.
    pub fn settle(&mut self, moves: bool) {
        let (x, y) = self.place();
        let at = [x as f32, y as f32];
        if moves && theme::moves() { self.at.set(at) } else { self.at.snap(at) };
    }

    /// The choices changed somewhere else.
    pub fn follow(&mut self, settings: &Settings, screen: (f64, f64)) {
        let same = self.screen == screen;
        (self.room, self.area, self.screen) = (room(settings), settings.record == "area", screen);
        self.frames.set_mirrored(settings.face.mirror);
        if self.hand == Hand::Away {
            self.face = settings.face.clone();
            self.settle(same);
        }
    }

    fn near_edge(&self, x: f32, y: f32) -> bool {
        let half = self.face.size as f32 / 2.0;
        let (dx, dy) = (x - half, y - half);
        if self.face.shape == "circle" { dx.hypot(dy) > half - GRIP } else { dx.abs().max(dy.abs()) > half - GRIP }
    }

    fn dragged(&mut self, d: &mut Drag, tx: &mut Tx) {
        let (w, h) = self.screen;
        match d.phase {
            Phase::Down => {
                let (x, y) = self.place();
                self.held = (x, y, self.face.size);
                self.hand = if self.edge { Hand::Size } else { Hand::Move };
            }
            Phase::Move => {
                let (x, y, size) = self.held;
                let (dx, dy) = (d.dx as f64, d.dy as f64);
                if self.hand == Hand::Size {
                    // The middle stays where it is.
                    let (cx, cy) = (x + size / 2.0, y + size / 2.0);
                    let (sx, sy) = (d.start_x as f64, d.start_y as f64);
                    let (before, now) = ((sx - cx).hypot(sy - cy), (sx + dx - cx).hypot(sy + dy - cy));
                    self.face.resize(size * now / before.max(1.0));
                    let half = self.face.size / 2.0;
                    self.face.move_to(cx - half, cy - half, w, h, self.room, false);
                    tx.instant();
                } else {
                    self.face.move_to(x + dx, y + dy, w, h, self.room, false);
                    tx.live_only();
                }
                self.settle(false);
                (self.out)(Say::Face(Box::new(self.face.clone())));
            }
            _ => {
                if self.hand == Hand::Move && d.dx.hypot(d.dy) > 2.0 {
                    let (x, y, _) = self.held;
                    self.face.move_to(x + d.dx as f64, y + d.dy as f64, w, h, self.room, true);
                }
                self.hand = Hand::Away;
                self.settle(true);
                (self.out)(Say::Face(Box::new(self.face.clone())));
                (self.out)(Say::FaceHover(true));
            }
        }
    }
}

pub fn view(s: &Stage, _: &mut Cx<Stage>) -> El {
    stage(s)
}

pub fn stage(s: &Stage) -> El {
    let mut sheet = el().w_full().h_full();
    if s.area {
        // Just outside the area, so it is not in the video.
        let (w, h) = (s.screen.0 as f32, s.screen.1 as f32);
        let [l, t, r, b] = s.room.map(|v| v as f32);
        sheet = sheet.child(el().key("area").pin(Some(l * w - 3.0), Some(t * h - 3.0), None, None)
            .size((r - l) * w + 6.0, (b - t) * h + 6.0).radius(4.0).border(2.0, look().red));
    }
    if !(s.seen && s.face.visible) {
        return sheet;
    }
    let size = s.face.size as f32;
    let corner = radius(&s.face.shape, s.face.size) as f32;
    let hover = s.out.clone();
    sheet.child(el().key("face").size(size, size).radius(corner).hit().pin(Some(0.0), Some(0.0), None, None)
        .live_offset(s.at.smooth(Spring::new(0.3, 0.0)))
        .cursor(match (s.hand, s.edge) {
            (Hand::Move, _) => Cursor::Grabbing,
            (Hand::Size, _) | (_, true) => Cursor::ResizeNwse,
            _ => Cursor::Grab,
        })
        .box_shadow(Shadow { x: 0.0, y: 4.0, blur: 22.0, spread: 0.0, color: Color::BLACK.alpha(0.34), inset: false })
        .child(el().w_full().h_full().radius(corner).native_surface(&s.frames, SurfaceFit::Fill))
        .child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).radius(corner).border(1.5, Color::WHITE.alpha(0.9)))
        .on_pointer_move_local(|s: &mut Stage, p: PointerEvent, tx: &mut Tx| {
            let edge = s.near_edge(p.x, p.y);
            if s.hand != Hand::Away || edge == s.edge { tx.live_only() } else { s.edge = edge }
        })
        .on_hover_change(move |s: &mut Stage, over, _| if s.hand == Hand::Away { hover(Say::FaceHover(over)) })
        .on_drag(Stage::dragged))
}
