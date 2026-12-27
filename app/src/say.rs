//! What the windows tell the app. A window never changes the app by itself.

use crate::options::Page;
use rune::Phase;
use send_core::Settings;
use send_core::settings::Face;
use send_engine::Device;
use std::path::PathBuf;
use std::sync::Arc;

pub type Change = Arc<dyn Fn(&mut Settings) + Send + Sync>;
pub type Out = Arc<dyn Fn(Say) + Send + Sync>;

/// What has to happen after a choice, besides keeping it.
#[derive(Clone, Copy, PartialEq)]
pub enum Then {
    Nothing,
    Devices,
    Place,
}

#[derive(Clone)]
pub enum Say {
    /// The same words as the command line.
    Do(&'static str),
    Record,
    Close,
    Gear,
    CloseSide,
    /// The pointer is over this button of the bar, or over none.
    Tip(Option<usize>),
    Inside(bool),
    Drag(Phase, f32, f32),
    Page(Page),
    Set(Change, Then, Page),
    Window(Device),
    AreaFirst,
    Area(Option<[f64; 4]>),
    Folder,
    Take(PathBuf),
    NiriKeys,
    EditNotes,
    Notes(String),
    ShowNotes,
    ToMark,
    /// The face was moved or resized by hand.
    Face(Box<Face>),
    /// One of its buttons.
    FaceButton(Box<Face>),
    FaceHover(bool),
    CardClosed { again: bool },
    CardSize(bool),
    Trim(PathBuf, f64, f64),
    /// The desktop changed between dark and light.
    Look,
}
